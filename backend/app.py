"""Sermon Cut — Modal backend.

One endpoint. POST base64-encoded audio, get back a Whisper transcript plus
two LLM calls: one locates the sermon inside the full service recording, the
other writes its YouTube title, description and chapters.

The endpoint itself runs on a small CPU container that Modal doesn't
preempt; it hands the audio to a GPU function (`transcribe_gpu`) and runs
the analysis when that returns. GPU containers can be preempted at any
time: Modal then reruns `transcribe_gpu` from its stored input, and the
endpoint just waits longer. (When it all ran in the GPU endpoint, a
preemption lost the request: there was no stored input to rerun.)

    modal deploy app.py     # deploy
    modal serve app.py      # hot-reload dev

Needs one workspace secret named `openrouter-api-key`:

    OPENROUTER_API_KEY   (required)  your OpenRouter key
    FIND_MODELS          (optional)  comma-separated, tried in order to find the
                                     sermon; defaults to Sonnet 5.5, then Haiku 5.5
    WRITE_MODELS         (optional)  the same for writing about it; defaults to
                                     Haiku 5.5, then Sonnet 5.5
                                     (ANALYSIS_MODEL is no longer read)
    WHISPER_MODEL        (optional)  defaults to large-v3-turbo
    API_TOKEN            (optional)  if set, callers must send
                                     `Authorization: Bearer <token>`
"""

import asyncio
import json
import os
import tempfile

import modal
from fastapi import Request
from fastapi.responses import JSONResponse

from analysis import (
    BodyTooLarge,
    analyze_in_two_steps,
    build_response,
    clean_plan_context,
    openrouter_client_kwargs,
    parse_analysis,
    read_body_capped,
    run_analysis_safely,
)

app = modal.App("youtube-clipper")

GPU = "T4"
# 45 min for the whole request: a 3-hour service (the app's limit) takes well
# under 15 to transcribe, even with a preempted try or two. The app waits up
# to 55 minutes (modal::Limits in src-tauri/src/modal.rs), so it never gives
# up on a request the server is still working on.
TIMEOUT = 2700
# One transcription try on the GPU. A 1h42 service took 3 minutes.
GPU_TIMEOUT = 1200

# Baked into the image at build time. Secrets aren't available during the
# build, so a WHISPER_MODEL override downloads at runtime instead.
DEFAULT_WHISPER_MODEL = "large-v3-turbo"
MODEL_DIR = "/models"


def download_whisper_model():
    from faster_whisper import download_model

    download_model(DEFAULT_WHISPER_MODEL, cache_dir=MODEL_DIR)


# faster-whisper (CTranslate2) needs CUDA 12's cuBLAS and cuDNN 9 at runtime,
# which a plain debian_slim image doesn't have.
image = (
    modal.Image.from_registry("nvidia/cuda:12.4.1-cudnn-runtime-ubuntu22.04", add_python="3.11")
    .apt_install("ffmpeg")
    .pip_install("faster-whisper", "openai", "fastapi")
    # copy=True: app.py imports analysis, and run_function imports app.py
    # during the build, so the module has to be in the image before it.
    .add_local_python_source("analysis", copy=True)
    .run_function(download_whisper_model)
)

# The endpoint's container: no GPU, no CUDA, no Whisper.
web_image = (
    modal.Image.debian_slim(python_version="3.11")
    .pip_install("openai", "fastapi")
    .add_local_python_source("analysis")
)

# Whisper does better on religious vocabulary when primed with it.
WHISPER_PROMPT = (
    "This is a Christian sermon. Religious terms: Jesus Christ, Holy Spirit, God, "
    "Lord, Scripture, Bible, Gospel, salvation, repentance, faith, grace, sin, "
    "righteousness, sanctification, redemption, atonement, resurrection, "
    "crucifixion, Messiah, apostle, disciple, Pharisee, parable, commandment, "
    "covenant, prophecy, amen, hallelujah, prayer, worship, blessing, tithe, "
    "offering."
)

# Edit these to retarget the analysis at a different kind of service.
# Two calls: FIND_PROMPT reads the whole service and says where the main
# sermon is and who preached; WRITE_PROMPT reads only that sermon and writes
# its YouTube title, description and chapters. Both get the church's service
# plan when the app sends one ({plan_section}).
FIND_PROMPT = """This is a Youth Service video. Find the MAIN SERMON to clip for YouTube.

IMPORTANT: Respond ONLY in English, whatever language is spoken.

CRITICAL: Youth services often have MULTIPLE teaching segments:
1. SHORT opening message (10-20 min) - often a student or youth leader
2. Announcements / Testimonies / Offering (5-15 min)
3. MAIN SERMON (25-45 min) - usually the youth pastor, happens AFTER announcements

Scan the ENTIRE transcript for ALL teaching segments. When the service plan
below marks the main sermon, cut that one. Without a plan, cut the LONGEST
teaching segment; it is usually in the SECOND HALF of the service.

The sermon:
- STARTS when the main speaker begins teaching (usually with scripture or "today we're talking about...")
- ENDS when the preacher's own closing prayer finishes ("Amen", "in Jesus' name", "in the name of
  the Father..."); if they don't pray, at their last words
- ENDS BEFORE the first music break after the teaching (marked "[… with little or no speech,
  probably music …]"). Anything after that break is never part of the sermon, even if it sounds
  like the same prayer going on: it is another person's prayer, the blessing, or announcements

The transcript has one numbered line per stretch of speech ("L123 | ..."), and a "— 0:35 —" line
every five minutes to show the time.

Return JSON:
- sermon_found: true,
  start_line: the number of the line where the sermon starts, and start_quote: that line's first
  6-10 words, copied exactly as written there;
  end_line: the number of the LAST line of the sermon (e.g. the one with the closing prayer's last
  "Amen"), and end_quote: that line's last 6-10 words, copied exactly as written there;
  preacher: the main sermon's speaker (full name from the plan when there is one, spelled as there,
  else as said in the transcript, else null), reason: one or two sentences on why this talk
- If there is NO sermon: sermon_found false, the rest null, and reason says why
{plan_section}
TRANSCRIPT:
{transcript}"""

WRITE_PROMPT = """Write the YouTube details for a sermon from a Youth Service.

IMPORTANT: Respond ONLY in English, whatever language is spoken.

The sermon runs from {start} to {end}. Preacher: {preacher}.
{plan_section}
Your tasks:
1. A catchy YouTube title (3-7 words) - punchy, clickable (unless the plan gives the title)
2. Exactly 3 sentences for the description - start with a rhetorical question that hooks the reader, then describe the themes naturally in an inviting tone
3. 3-6 chapters as [timestamp, title] pairs, using the ABSOLUTE TIMESTAMPS from the transcript below as H:MM:SS without brackets, all between {start} and {end}; the first at {start}

Return JSON: {{"title": "...", "description": "...", "chapters": [["{start}", "Intro"], ...]}}

SERMON TRANSCRIPT:
{transcript}"""

# Tried in order: the next one when an answer is missing or doesn't make
# sense (see analysis.first_usable). Finding the sermon is the hard part and
# gets Sonnet (Haiku picked the wrong talk with these rules); writing about
# it is easy and gets Haiku.
DEFAULT_FIND_MODELS = "anthropic/claude-sonnet-5.5,anthropic/claude-haiku-5.5"
DEFAULT_WRITE_MODELS = "anthropic/claude-haiku-5.5,anthropic/claude-sonnet-5.5"

CORS = {"Access-Control-Allow-Origin": "*"}


def fail(message: str, status: int = 500):
    return JSONResponse(
        content={"success": False, "error": message},
        status_code=status,
        headers=CORS,
    )


_whisper_models = {}


def get_whisper_model():
    """Load the Whisper model once per container."""
    model_name = os.environ.get("WHISPER_MODEL", DEFAULT_WHISPER_MODEL)
    model = _whisper_models.get(model_name)
    if model is None:
        from faster_whisper import WhisperModel

        print(f"[INFO] Loading faster-whisper ({model_name})...")
        model = WhisperModel(
            model_name,
            device="cuda",
            compute_type="float16",
            download_root=MODEL_DIR,
        )
        _whisper_models[model_name] = model
    return model_name, model


def transcribe(audio_path: str):
    """Run faster-whisper. Returns (segments, full_text)."""
    model_name, model = get_whisper_model()
    print(f"[INFO] Transcribing with faster-whisper ({model_name})...")

    fw_segments, info = model.transcribe(
        audio_path,
        language="en",
        initial_prompt=WHISPER_PROMPT,
        vad_filter=True,
    )

    segments, full_text = [], ""
    for seg in fw_segments:
        segments.append({"start": seg.start, "end": seg.end, "text": seg.text})
        full_text += seg.text

    print(f"[INFO] Language: {info.language} (prob {info.language_probability:.2f})")
    print(f"[INFO] Duration: {int(info.duration // 60)}:{int(info.duration % 60):02d}")
    print(f"[INFO] Done: {len(full_text)} chars, {len(segments)} segments")
    return segments, full_text


def models_from(name: str, default: str):
    return [m.strip() for m in os.environ.get(name, default).split(",") if m.strip()]


def ask_model(model: str, prompt: str, schema: dict) -> dict:
    """One OpenRouter call; the parsed JSON answer."""
    from openai import OpenAI

    # timeout=120 s, max_retries=1: a hung call raises APITimeoutError, and
    # first_usable moves on to the next model.
    client = OpenAI(**openrouter_client_kwargs(os.environ["OPENROUTER_API_KEY"]))
    message = client.chat.completions.create(
        model=model,
        max_tokens=8000,
        response_format=schema,
        messages=[{"role": "user", "content": prompt}],
    )
    if not message.choices:
        raise ValueError("Analysis model returned no choices")
    return parse_analysis(message.choices[0].message.content)


def analyze(segments: list, plan_context=None) -> dict:
    """Find the sermon, then write about it, with the church's service plan
    when the app sent one. Returns the raw analysis dict."""
    find_models = models_from("FIND_MODELS", DEFAULT_FIND_MODELS)
    write_models = models_from("WRITE_MODELS", DEFAULT_WRITE_MODELS)
    print(f"[INFO] Analyzing transcript: find with {', '.join(find_models)}; "
          f"write with {', '.join(write_models)}")
    return analyze_in_two_steps(segments, plan_context, ask_model,
                                FIND_PROMPT, WRITE_PROMPT, find_models, write_models)


@app.function(
    image=image,
    gpu=GPU,
    timeout=GPU_TIMEOUT,
    # Errors other than preemption (which Modal reruns anyway).
    retries=modal.Retries(max_retries=1, initial_delay=5.0),
    secrets=[modal.Secret.from_name("openrouter-api-key")],
)
def transcribe_gpu(audio: bytes) -> tuple:
    """Transcribe on the GPU. Returns (segments, full_text). Safe to rerun:
    it only reads its input."""
    with tempfile.NamedTemporaryFile(suffix=".ogg") as f:
        f.write(audio)
        f.flush()
        print(f"[INFO] Received {len(audio) / 1024 / 1024:.1f} MB of audio")
        try:
            return transcribe(f.name)
        except Exception as e:
            print(f"[ERROR] Transcription failed: {e!r}")
            failure = f"{type(e).__name__}: {e}"
    # A plain error, raised outside the except block so it carries no
    # context: the endpoint's image can't rebuild Whisper's own exception
    # types (e.g. av.error.EOFError).
    raise RuntimeError(failure)


@app.function(
    image=web_image,
    timeout=TIMEOUT,
    # Never preempted: it holds the request, which can't be replayed.
    nonpreemptible=True,
    secrets=[modal.Secret.from_name("openrouter-api-key")],
)
@modal.fastapi_endpoint(method="POST")
async def transcribe_audio(request: Request):
    """Transcribe audio and locate the sermon.

    Request:  {"audio_base64": "...", "plan_context"?: "..."}  — 16 kHz mono
              Opus works well; plan_context is the church's service plan
              (optional, capped at MAX_PLAN_CONTEXT; older apps don't send it)
    Response: {"success", "segments", "text", "sermon_analysis", "analysis_error"?}
    A failed analysis keeps the transcript: sermon_analysis is null and
    analysis_error says why. Bodies over MAX_BODY_BYTES get a 413 before
    they are parsed. A failed transcription is a 500 with
    {"success": false, "error": ...}.
    """
    import base64

    expected = os.environ.get("API_TOKEN")
    authorization = request.headers.get("authorization")
    if expected and authorization != f"Bearer {expected}":
        return fail("Unauthorized", 401)

    try:
        body = await read_body_capped(
            request.headers.get("content-length"), request.stream()
        )
    except BodyTooLarge as e:
        return fail(str(e), 413)

    try:
        data = json.loads(body)
    except ValueError:
        return fail("Request body must be JSON", 400)
    if not isinstance(data, dict):
        return fail("Request body must be a JSON object", 400)
    del body

    plan_context = clean_plan_context(data.get("plan_context"))
    # Its size only: it names people.
    print(f"[INFO] Service plan: {len(plan_context) if plan_context else 0} chars")
    audio_base64 = data.get("audio_base64")
    if not audio_base64:
        return fail("audio_base64 is required", 400)
    try:
        audio = base64.b64decode(audio_base64, validate=True)
    except ValueError:
        return fail("audio_base64 isn't valid base64", 400)
    del data, audio_base64

    try:
        segments, full_text = await transcribe_gpu.remote.aio(audio)
    except Exception as e:
        print(f"[ERROR] Transcription failed: {e!r}")
        return fail(f"Transcription failed: {e}")

    # The analysis call blocks for up to a couple of minutes; keep it off the loop.
    analysis, analysis_error = await asyncio.to_thread(run_analysis_safely, analyze, segments, plan_context)
    print(f"[INFO] Analysis: {analysis if analysis is not None else analysis_error}")

    return JSONResponse(
        content=build_response(segments, full_text, analysis, analysis_error),
        headers=CORS,
    )
