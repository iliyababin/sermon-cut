"""Pure helpers for the Modal backend.

No `modal` import here, so `python3 -m unittest discover backend` runs
anywhere. app.py imports these and the Modal image ships this file.
"""

import json
import math
import re
import traceback
from difflib import SequenceMatcher


def format_timestamp(seconds) -> str:
    """Always H:MM:SS. (With MM:SS below an hour, models sometimes dropped
    the hour from later times: "36:54" for 1:36:54.)"""
    total = max(0, int(seconds))
    hours, rest = divmod(total, 3600)
    minutes, secs = divmod(rest, 60)
    return f"{hours}:{minutes:02d}:{secs:02d}"


# Speech runs at about 2.5 words a second. A segment that lasts this much
# longer than its words take (Whisper stretches one over music) gets a
# marker, so the model can see the music it can't hear.
WORDS_PER_SECOND = 2.5
QUIET_SECONDS = 30


def format_transcript(segments) -> str:
    """One `[timestamp] text` line per segment, for the LLM prompt, and a
    marker line where there is a long stretch with little or no speech."""
    quiet = dict(quiet_stretches(segments))
    lines = []
    for s in segments:
        lines.append(f"[{format_timestamp(s['start'])}] {s['text']}\n")
        at = s["start"] + len(s["text"].split()) / WORDS_PER_SECOND
        if at in quiet:
            lines.append(f"[{format_timestamp(at)}] [… about {round(quiet[at] / 60) or 1} min "
                         "with little or no speech, probably music …]\n")
    return "".join(lines)


# A time line in the numbered transcript this often, so the model can judge
# how long each talk runs without copying times.
TIME_MARK_SECONDS = 5 * 60


def format_numbered_transcript(segments) -> str:
    """The transcript for finding the sermon: one `L<n> | text` line per
    segment (n is its index), the music markers, and a `— 0:35 —` line
    every five minutes. No time on the lines themselves: the model answers
    with line numbers, and the times come from the segments (models copied
    timestamps wrong; see `resolve_lines`)."""
    quiet = dict(quiet_stretches(segments))
    lines, next_mark = [], 0
    for i, s in enumerate(segments):
        while s["start"] >= next_mark:
            lines.append(f"— {format_timestamp(next_mark)[:-3]} —\n")
            next_mark += TIME_MARK_SECONDS
        lines.append(f"L{i} | {s['text'].strip()}\n")
        at = s["start"] + len(s["text"].split()) / WORDS_PER_SECOND
        if at in quiet:
            lines.append(f"[… about {round(quiet[at] / 60) or 1} min with little or no speech, probably music …]\n")
    return "".join(lines)


def _words(text: str):
    return re.findall(r"[0-9a-zа-яё']+", str(text).lower())


# How far from the model's line its quote is looked for, in lines, and how
# much of the quote must match there.
QUOTE_RADIUS = 20
QUOTE_MIN_MATCH = 0.8


def locate_quote(segments, quote, near: int, which: str):
    """The line where `quote` starts (`which` "start") or ends ("end"),
    searched within QUOTE_RADIUS lines of `near` (the model's line), or
    None when it isn't there well enough. Of several matches (a closing
    "amen, amen" repeats), the one nearest `near`. Words are compared
    without case or punctuation, and the quote may run across lines."""
    q = _words(quote or "")
    if len(q) < 2 or not segments:
        return None
    lo, hi = max(0, near - QUOTE_RADIUS), min(len(segments), near + QUOTE_RADIUS + 1)
    words, owners = [], []
    for i in range(lo, hi):
        for w in _words(segments[i]["text"]):
            words.append(w)
            owners.append(i)
    best = None
    for k in range(len(words)):
        blocks = [b for b in SequenceMatcher(None, q, words[k:k + len(q) + 2], autojunk=False).get_matching_blocks() if b.size]
        if not blocks or blocks[0].b != 0:
            continue
        score = sum(b.size for b in blocks) / len(q)
        line = owners[k] if which == "start" else owners[k + blocks[-1].b + blocks[-1].size - 1]
        key = (score, -abs(line - near))
        if best is None or key > best[0]:
            best = (key, line)
    return best[1] if best and best[0][0] >= QUOTE_MIN_MATCH else None


def resolve_lines(found: dict, segments) -> dict:
    """A find answer with the sermon's times filled in from its lines: the
    start of its first line and the end of its last, each line checked
    against its quote (and moved to where the quote is, nearby). Without
    usable lines, the times stay unset and `find_problem` says so."""
    if found.get("sermon_found") is False or not segments:
        return found
    out = dict(found)
    for which in ("start", "end"):
        line = found.get(f"{which}_line")
        if isinstance(line, bool) or not isinstance(line, int) or not 0 <= line < len(segments):
            out[f"sermon_{which}"] = None
            continue
        quoted = locate_quote(segments, found.get(f"{which}_quote"), line, which)
        if quoted is not None and quoted != line:
            print(f"[INFO] The {which} quote is on line {quoted}, not {line}; using {quoted}")
            line = quoted
        elif quoted is None:
            print(f"[WARN] The {which} quote isn't near line {line}; using the line")
        out[f"{which}_line"] = line
        seconds = segments[line]["start"] if which == "start" else math.ceil(segments[line]["end"])
        out[f"sermon_{which}"] = format_timestamp(seconds)
    return out


def parse_time_to_seconds(time_str):
    """Convert H:MM:SS, MM:SS or plain seconds to whole seconds.

    Returns None for anything that isn't a time (None, empty, garbage,
    negative parts, more than three parts).
    """
    if time_str is None or isinstance(time_str, bool):
        return None
    if isinstance(time_str, (int, float)):
        return int(time_str) if time_str >= 0 else None
    # Models sometimes copy a time as the transcript shows it: "[58:10]".
    parts = str(time_str).strip().strip("[]").strip().split(":")
    if not parts or len(parts) > 3:
        return None
    try:
        seconds = 0.0
        for part in parts:
            value = float(part)
            if value < 0 or value != value:  # negative or NaN
                return None
            seconds = seconds * 60 + value
    except ValueError:
        return None
    if seconds == float("inf"):
        return None
    return int(seconds)


_FENCE_START = re.compile(r"^```[a-zA-Z]*\s*")
_FENCE_END = re.compile(r"\s*```$")


def parse_analysis(content):
    """Turn the LLM's message content into a dict.

    Raises ValueError when there is no usable JSON object, so the caller can
    report it as an analysis failure.
    """
    if content is None:
        raise ValueError("Analysis model returned no content")
    text = str(content).strip()
    text = _FENCE_START.sub("", text)
    text = _FENCE_END.sub("", text).strip()

    start = text.find("{")
    if start == -1:
        raise ValueError("Analysis model returned no JSON object")
    try:
        obj, _ = json.JSONDecoder().raw_decode(text, start)
    except json.JSONDecodeError as e:
        raise ValueError(f"Could not parse analysis JSON: {e}") from e
    if not isinstance(obj, dict):
        raise ValueError("Analysis JSON is not an object")
    return obj


def _chapters(raw):
    if not isinstance(raw, list):
        return None
    chapters = []
    for ch in raw:
        # Skip malformed chapters rather than failing after transcription.
        if not isinstance(ch, (list, tuple)) or len(ch) < 2:
            continue
        time = parse_time_to_seconds(ch[0])
        if time is None:
            continue
        chapters.append({"time": time, "title": ch[1]})
    return chapters or None


def shape_analysis(analysis: dict) -> dict:
    """The `sermon_analysis` object the desktop app reads."""

    def seconds(key):
        value = analysis.get(key)
        return parse_time_to_seconds(value) if value else None

    if analysis.get("sermon_found") is False:
        # Nothing to cut: every field is null and `reason` says why.
        reason = analysis.get("reason")
        return {
            "sermon_start": None,
            "sermon_end": None,
            "title": None,
            "description": None,
            "chapters": None,
            "reason": reason if isinstance(reason, str) else None,
        }

    preacher = analysis.get("preacher")
    preacher = preacher.strip() if isinstance(preacher, str) else None
    return {
        "sermon_start": seconds("sermon_start"),
        "sermon_end": seconds("sermon_end"),
        "title": analysis.get("title"),
        "description": analysis.get("description"),
        "chapters": _chapters(analysis.get("chapters")),
        "preacher": preacher or None,
    }


# --- The service plan ------------------------------------------------------

# The app sends at most 4 KB of the church's Planning Center plan for the
# recording (src-tauri/src/planning_center.rs, plan_context); anything
# longer is cut here too.
MAX_PLAN_CONTEXT = 4096

# Where `{plan_section}` goes in the find prompt.
FIND_PLAN_SECTION = """
THE CHURCH'S SERVICE PLAN for this recording, from Planning Center (who was
scheduled to speak, and the order of service; songs left out):
---
{plan}
---
Use the plan to tell which talk is the main sermon: an item called "Main
Sermon" (or the plan's equivalent, e.g. "Проповедь") marks the one to cut
when there are several, even if another talk is longer. Take the preacher's
full name from the plan, spelled exactly as there. The plan doesn't say when
things happened: sermon_start and sermon_end come only from the transcript's
timestamps. If the plan and the transcript disagree about who spoke, trust
the transcript.
"""

# Where `{plan_section}` goes in the write prompt.
WRITE_PLAN_SECTION = """
THE CHURCH'S SERVICE PLAN for this recording, from Planning Center (songs
left out):
---
{plan}
---
If the plan gives this sermon's title, use it as the YouTube title (fix only
its spelling and capitalisation). Spell names as the plan does.
"""


def clean_plan_context(raw):
    """The plan context from a request: a non-empty string, capped, or None
    (missing, empty, or not a string, as from an older app)."""
    if not isinstance(raw, str):
        return None
    text = raw.strip()[:MAX_PLAN_CONTEXT].strip()
    return text or None


def build_prompt(template: str, section: str, plan_context=None, **fields) -> str:
    """`template` filled with `fields`, and the plan's `section` where it says
    `{plan_section}` (nothing there without a plan)."""
    plan = clean_plan_context(plan_context)
    plan_section = section.format(plan=plan) if plan else ""
    return template.format(plan_section=plan_section, **fields)


# --- Two calls: find the sermon, then write about it -----------------------

def _nullable(kind):
    return {"type": [kind, "null"]}


FIND_SCHEMA = {
    "type": "json_schema",
    "json_schema": {
        "name": "sermon_location",
        "strict": True,
        "schema": {
            "type": "object",
            "properties": {
                "sermon_found": {"type": "boolean"},
                "start_line": _nullable("integer"),
                "start_quote": _nullable("string"),
                "end_line": _nullable("integer"),
                "end_quote": _nullable("string"),
                "preacher": _nullable("string"),
                "reason": {"type": "string"},
            },
            # Strict mode wants every property listed; absent values are null.
            "required": ["sermon_found", "start_line", "start_quote", "end_line", "end_quote", "preacher", "reason"],
            "additionalProperties": False,
        },
    },
}

WRITE_SCHEMA = {
    "type": "json_schema",
    "json_schema": {
        "name": "sermon_details",
        "strict": True,
        "schema": {
            "type": "object",
            "properties": {
                "title": {"type": "string"},
                "description": {"type": "string"},
                "chapters": {
                    "type": "array",
                    "items": {"type": "array", "items": {"type": "string"}},
                },
            },
            "required": ["title", "description", "chapters"],
            "additionalProperties": False,
        },
    },
}

# A "sermon" shorter than this is a wrong answer (an opening word, a prayer).
MIN_SERMON_SECONDS = 5 * 60
# Chapters may start a little before the cut (it snaps to a keyframe).
CHAPTER_SLACK_SECONDS = 30


# A stretch with little speech this long, in the last part of the sermon,
# is the music after it: the cut ends there. (Models read on past it into
# another person's prayer.)
END_BREAK_SECONDS = 60
END_BREAK_FROM = 2 / 3


def quiet_stretches(segments):
    """(start, seconds) of each stretch with little or no speech, as marked
    by format_transcript."""
    out = []
    for i, s in enumerate(segments):
        next_start = segments[i + 1]["start"] if i + 1 < len(segments) else s.get("end", s["start"])
        spoken = len(s["text"].split()) / WORDS_PER_SECOND
        quiet = next_start - s["start"] - spoken
        if quiet > QUIET_SECONDS:
            out.append((s["start"] + spoken, quiet))
    return out


def end_before_music(segments, start: int, end: int) -> int:
    """`end`, or the start of the first long quiet stretch in the last part
    of the sermon when there is one."""
    from_ = start + (end - start) * END_BREAK_FROM
    for at, seconds in quiet_stretches(segments):
        if seconds >= END_BREAK_SECONDS and from_ <= at < end:
            return int(at) + 1
    return end


def find_problem(found: dict, duration: float):
    """Why a find answer can't be used, or None. A "no sermon" answer is
    usable (it is checked with the fallback model by the caller)."""
    if found.get("sermon_found") is False:
        return None
    start = parse_time_to_seconds(found.get("sermon_start"))
    end = parse_time_to_seconds(found.get("sermon_end"))
    if start is None or end is None:
        return f"no sermon start or end ({found.get('sermon_start')!r} to {found.get('sermon_end')!r})"
    if end <= start:
        return f"the sermon ends ({end}s) before it starts ({start}s)"
    if end > duration + 60:
        return f"the sermon ends ({end}s) after the recording ({int(duration)}s)"
    if end - start < MIN_SERMON_SECONDS:
        return f"the sermon is only {end - start}s long"
    return None


def write_problem(written: dict):
    """Why a write answer can't be used, or None."""
    title = written.get("title")
    if not isinstance(title, str) or not title.strip():
        return "no title"
    description = written.get("description")
    if not isinstance(description, str) or not description.strip():
        return "no description"
    return None


def sermon_segments(segments, start: int, end: int):
    """The segments that overlap the sermon."""
    return [s for s in segments if s["end"] > start and s["start"] < end]


def chapters_within(raw, start: int, end: int):
    """The chapters (as [time, title] pairs) that fall inside the sermon."""
    if not isinstance(raw, list):
        return None
    kept = []
    for ch in raw:
        if not isinstance(ch, (list, tuple)) or len(ch) < 2:
            continue
        time = parse_time_to_seconds(ch[0])
        if time is None or time < start - CHAPTER_SLACK_SECONDS or time >= end:
            continue
        kept.append([ch[0], ch[1]])
    return kept or None


def first_usable(ask, models, prompt, schema, problem_of, step: str):
    """Ask each model in turn until one gives a usable answer. Returns
    (answer, model). Raises ValueError with the last problem when none does.
    A "no sermon" find answer from all but the last model counts as a
    problem, so the stronger model confirms it."""
    last, no_sermon = None, None
    for i, model in enumerate(models):
        try:
            answer = ask(model, prompt, schema)
            problem = problem_of(answer)
            if problem is None and step == "find" and answer.get("sermon_found") is False \
                    and i < len(models) - 1:
                no_sermon = (answer, model)
                problem = "no sermon found"
        except Exception as e:  # noqa: BLE001 — try the next model
            problem = f"{type(e).__name__}: {e}"
        if problem is None:
            return answer, model
        print(f"[WARN] {step} with {model}: {problem}")
        last = problem
    if no_sermon:
        # The stronger model couldn't answer: keep the earlier "no sermon".
        return no_sermon
    raise ValueError(f"No usable {step} answer: {last}")


def analyze_in_two_steps(segments, plan_context, ask, find_template, write_template,
                         find_models, write_models=None):
    """Find the sermon (whole transcript, plan), then write its title,
    description and chapters (the sermon's transcript only, plan). `ask`
    is `(model, prompt, schema) -> dict`; each call tries its models in
    order (`write_models` defaults to `find_models`).
    Returns one analysis dict in the shape `shape_analysis` reads. A failed
    write keeps the cut: title, description and chapters are then null."""
    duration = segments[-1]["end"] if segments else 0
    find_prompt = build_prompt(find_template, FIND_PLAN_SECTION, plan_context,
                               transcript=format_numbered_transcript(segments))
    found, find_model = first_usable(ask, find_models, find_prompt, FIND_SCHEMA,
                                     lambda a: find_problem(resolve_lines(a, segments), duration), "find")
    found = resolve_lines(found, segments)
    print(f"[INFO] Found the sermon with {find_model}: lines {found.get('start_line')}–{found.get('end_line')}")
    if found.get("sermon_found") is False:
        return found

    start = parse_time_to_seconds(found["sermon_start"])
    end = parse_time_to_seconds(found["sermon_end"])
    clipped = end_before_music(segments, start, end)
    if clipped != end:
        print(f"[INFO] Ending the sermon at the music at {format_timestamp(clipped)}, "
              f"not {format_timestamp(end)}")
        end = clipped
        found = {**found, "sermon_end": format_timestamp(end)}
    preacher = found.get("preacher") if isinstance(found.get("preacher"), str) else None
    write_prompt = build_prompt(
        write_template, WRITE_PLAN_SECTION, plan_context,
        start=format_timestamp(start), end=format_timestamp(end),
        preacher=preacher or "unknown",
        transcript=format_transcript(sermon_segments(segments, start, end)))
    analysis = {**found, "title": None, "description": None, "chapters": None}
    try:
        written, write_model = first_usable(ask, write_models or find_models, write_prompt, WRITE_SCHEMA,
                                            write_problem, "write")
    except ValueError as e:
        print(f"[WARN] Keeping the cut without a title: {e}")
        return analysis
    print(f"[INFO] Wrote the details with {write_model}")
    analysis.update(title=written["title"].strip(), description=written["description"].strip(),
                    chapters=chapters_within(written.get("chapters"), start, end))
    return analysis


def build_response(segments, text, analysis, analysis_error=None) -> dict:
    """Success body. `analysis` None means the AI step failed; the transcript
    is still returned and `analysis_error` says why."""
    body = {
        "success": True,
        "segments": segments,
        "text": text,
        "sermon_analysis": shape_analysis(analysis) if analysis is not None else None,
    }
    if analysis is None:
        body["analysis_error"] = analysis_error or "Analysis failed"
    return body


def run_analysis_safely(analyze_fn, *args, **kwargs):
    """Call analyze_fn and never raise. Returns (analysis, error)."""
    try:
        analysis = analyze_fn(*args, **kwargs)
        if not isinstance(analysis, dict):
            raise ValueError("Analysis did not return an object")
        return analysis, None
    except Exception as e:  # noqa: BLE001 — any failure must keep the transcript
        print(f"[ERROR] Analysis failed: {e}")
        traceback.print_exc()
        return None, f"{type(e).__name__}: {e}"


# --- OpenRouter client -----------------------------------------------------

OPENROUTER_BASE_URL = "https://openrouter.ai/api/v1"
# The client timeout is the deadline. A hung request raises
# openai.APITimeoutError, which run_analysis_safely turns into analysis_error
# with the transcript kept. (A ThreadPoolExecutor `with` block would not work
# as a deadline: leaving it waits for the hung thread.)
OPENROUTER_TIMEOUT_SECONDS = 120
OPENROUTER_MAX_RETRIES = 1


def openrouter_client_kwargs(api_key: str) -> dict:
    """Keyword arguments for `openai.OpenAI(...)`."""
    return {
        "base_url": OPENROUTER_BASE_URL,
        "api_key": api_key,
        "timeout": OPENROUTER_TIMEOUT_SECONDS,
        "max_retries": OPENROUTER_MAX_RETRIES,
    }


# --- Request size cap ------------------------------------------------------

# Base64 audio of a long service is well under this; anything bigger is
# rejected before it is buffered in full or parsed.
MAX_BODY_BYTES = 300 * 1024 * 1024


class BodyTooLarge(Exception):
    """The request body is over the cap."""

    def __init__(self, cap: int):
        super().__init__(f"Request body is larger than {cap // (1024 * 1024)} MB")
        self.cap = cap


def declared_length(header_value):
    """Content-Length as an int, or None when missing or not a valid number."""
    if header_value is None:
        return None
    try:
        value = int(str(header_value).strip())
    except ValueError:
        return None
    return value if value >= 0 else None


async def read_body_capped(content_length, chunks, cap: int = MAX_BODY_BYTES) -> bytes:
    """Read an async iterable of byte chunks, refusing more than `cap` bytes.

    Raises BodyTooLarge before reading anything when Content-Length is over
    the cap, and otherwise stops as soon as the streamed total passes the cap
    (whether Content-Length was missing or wrong).
    """
    declared = declared_length(content_length)
    if declared is not None and declared > cap:
        raise BodyTooLarge(cap)
    buf = bytearray()
    async for chunk in chunks:
        if not chunk:
            continue
        if len(buf) + len(chunk) > cap:
            raise BodyTooLarge(cap)
        buf.extend(chunk)
    return bytes(buf)
