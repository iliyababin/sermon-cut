"""Tests for analysis.py. Run: python3 -m unittest discover backend"""

import asyncio
import contextlib
import io
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from analysis import (  # noqa: E402
    MAX_BODY_BYTES,
    OPENROUTER_MAX_RETRIES,
    OPENROUTER_TIMEOUT_SECONDS,
    MAX_PLAN_CONTEXT,
    FIND_SCHEMA,
    MIN_SERMON_SECONDS,
    WRITE_SCHEMA,
    BodyTooLarge,
    analyze_in_two_steps,
    build_prompt,
    build_response,
    format_numbered_transcript,
    locate_quote,
    resolve_lines,
    chapters_within,
    end_before_music,
    find_problem,
    clean_plan_context,
    declared_length,
    format_timestamp,
    format_transcript,
    parse_analysis,
    openrouter_client_kwargs,
    parse_time_to_seconds,
    read_body_capped,
    run_analysis_safely,
)

SEGMENTS = [{"start": 0.0, "end": 4.2, "text": " Good morning."}]


class ParseAnalysisTests(unittest.TestCase):
    def test_none_content_raises(self):
        with self.assertRaises(ValueError):
            parse_analysis(None)

    def test_plain_json(self):
        self.assertEqual(parse_analysis('{"sermon_found": false, "reason": "x"}'),
                         {"sermon_found": False, "reason": "x"})

    def test_fenced_json(self):
        content = '```json\n{"sermon_found": true, "title": "Faith"}\n```'
        self.assertEqual(parse_analysis(content)["title"], "Faith")

    def test_bare_fence(self):
        self.assertTrue(parse_analysis('```\n{"sermon_found": true}\n```')["sermon_found"])

    def test_nested_braces_and_prose(self):
        content = (
            'Here you go: {"sermon_found": true, "meta": {"a": {"b": 1}}, '
            '"chapters": [["0:00", "Intro {part}"]]} trailing words'
        )
        obj = parse_analysis(content)
        self.assertEqual(obj["meta"], {"a": {"b": 1}})
        self.assertEqual(obj["chapters"][0][1], "Intro {part}")

    def test_garbage_raises(self):
        for content in ["", "no json here", "{not json", "[1, 2]", "   "]:
            with self.subTest(content=content), self.assertRaises(ValueError):
                parse_analysis(content)


class FormatTests(unittest.TestCase):
    def test_under_an_hour(self):
        # Always with the hour: models dropped it from later times otherwise.
        self.assertEqual(format_timestamp(0), "0:00:00")
        self.assertEqual(format_timestamp(59 * 60 + 59.9), "0:59:59")

    def test_past_an_hour(self):
        self.assertEqual(format_timestamp(75 * 60), "1:15:00")
        self.assertEqual(format_timestamp(3600), "1:00:00")
        self.assertEqual(format_timestamp(2 * 3600 + 5), "2:00:05")

    def test_transcript_lines(self):
        out = format_transcript([
            {"start": 65.4, "end": 66.0, "text": " Hello"},
            {"start": 66.5, "end": 67.5, "text": " Later on"},
        ])
        self.assertEqual(out, "[0:01:05]  Hello\n[0:01:06]  Later on\n")

    def test_long_stretches_with_little_speech_are_marked(self):
        # Whisper stretched one segment over three minutes of music, the way
        # it does at the end of a sermon.
        out = format_transcript([
            {"start": 5545.0, "end": 5548.0, "text": " we entrust our lives into your hands"},
            {"start": 5548.0, "end": 5721.0, "text": " Heavenly Father"},
            {"start": 5721.0, "end": 5722.0, "text": " God we give you all the glory"},
        ])
        self.assertEqual(out.splitlines(), [
            "[1:32:25]  we entrust our lives into your hands",
            "[1:32:28]  Heavenly Father",
            "[1:32:28] [… about 3 min with little or no speech, probably music …]",
            "[1:35:21]  God we give you all the glory",
        ])

    def test_steady_speech_and_short_pauses_are_not_marked(self):
        words = " ".join(["word"] * 75)  # 30 s of speech in a 40 s segment
        out = format_transcript([
            {"start": 0.0, "end": 40.0, "text": words},
            {"start": 40.0, "end": 41.0, "text": " next"},
            {"start": 65.0, "end": 66.0, "text": " after a 24 s pause"},
        ])
        self.assertNotIn("little or no speech", out)
        self.assertEqual(len(out.splitlines()), 3)

    def test_round_trip(self):
        for s in [0, 59, 3599, 3600, 4500, 7322]:
            self.assertEqual(parse_time_to_seconds(format_timestamp(s)), s)


class ParseTimeTests(unittest.TestCase):
    def test_valid(self):
        self.assertEqual(parse_time_to_seconds("1:15:00"), 4500)
        self.assertEqual(parse_time_to_seconds("01:15:00"), 4500)
        self.assertEqual(parse_time_to_seconds("75:00"), 4500)
        self.assertEqual(parse_time_to_seconds("0:05"), 5)
        self.assertEqual(parse_time_to_seconds(" 12:03.7 "), 723)
        self.assertEqual(parse_time_to_seconds("90"), 90)
        self.assertEqual(parse_time_to_seconds(90.9), 90)

    def test_invalid(self):
        for value in [None, "", "abc", "1:2:3:4", "1::2", "-1:00", "nan",
                      "inf", ":", True, -5, "1:xx"]:
            with self.subTest(value=value):
                self.assertIsNone(parse_time_to_seconds(value))


class BuildResponseTests(unittest.TestCase):
    def test_with_analysis(self):
        analysis = {
            "sermon_found": True,
            "sermon_start": "50:00",
            "sermon_end": "1:30:00",
            "title": "Faith Over Fear",
            "description": "Why?",
            "preacher": None,
            "reason": "longest",
            "chapters": [["50:00", "Intro"], ["bad", "skip"], ["x"], ["1:00:00", "Main"]],
        }
        body = build_response(SEGMENTS, " Good morning.", analysis)
        self.assertTrue(body["success"])
        self.assertEqual(body["segments"], SEGMENTS)
        self.assertEqual(body["text"], " Good morning.")
        self.assertNotIn("analysis_error", body)
        self.assertEqual(body["sermon_analysis"], {
            "sermon_start": 3000,
            "sermon_end": 5400,
            "title": "Faith Over Fear",
            "description": "Why?",
            "chapters": [{"time": 3000, "title": "Intro"}, {"time": 3600, "title": "Main"}],
            "preacher": None,
        })

    def test_the_preacher_is_returned(self):
        analysis = {"sermon_found": True, "sermon_start": "1:00", "sermon_end": "9:00",
                    "preacher": "  Peter Sample "}
        sa = build_response(SEGMENTS, "t", analysis)["sermon_analysis"]
        self.assertEqual(sa["preacher"], "Peter Sample")
        for missing in [{}, {"preacher": ""}, {"preacher": 7}]:
            with self.subTest(missing=missing):
                sa = build_response(SEGMENTS, "t", {"sermon_found": True, **missing})["sermon_analysis"]
                self.assertIsNone(sa["preacher"])

    def test_no_sermon_found_has_null_fields(self):
        analysis = {"sermon_found": False, "sermon_start": None, "sermon_end": None,
                    "title": None, "description": None, "preacher": None,
                    "reason": "none", "chapters": None}
        sa = build_response(SEGMENTS, "t", analysis)["sermon_analysis"]
        self.assertEqual(sa, {"sermon_start": None, "sermon_end": None, "title": None,
                              "description": None, "chapters": None, "reason": "none"})

    def test_no_sermon_found_passes_reason_and_nulls_the_rest(self):
        # Even if the model fills fields in, sermon_found=false means nothing to cut.
        analysis = {"sermon_found": False, "sermon_start": "1:00", "sermon_end": "9:00",
                    "title": "Stray", "description": "d", "preacher": "P",
                    "reason": "Only worship music, no teaching segment",
                    "chapters": [["1:00", "x"]]}
        sa = build_response(SEGMENTS, "t", analysis)["sermon_analysis"]
        self.assertEqual(sa["reason"], "Only worship music, no teaching segment")
        for key in ["sermon_start", "sermon_end", "title", "description", "chapters"]:
            self.assertIsNone(sa[key], key)

    def test_sermon_found_has_no_reason_key(self):
        analysis = {"sermon_found": True, "sermon_start": "1:00", "reason": "longest"}
        self.assertNotIn("reason", build_response(SEGMENTS, "t", analysis)["sermon_analysis"])

    def test_without_analysis(self):
        body = build_response(SEGMENTS, "t", None, "boom")
        self.assertTrue(body["success"])
        self.assertEqual(body["segments"], SEGMENTS)
        self.assertEqual(body["text"], "t")
        self.assertIsNone(body["sermon_analysis"])
        self.assertEqual(body["analysis_error"], "boom")


def app_prompt(name):
    """A prompt template from app.py, read without importing modal."""
    with open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "app.py"), encoding="utf-8") as f:
        app = f.read()
    return app.split(f'{name} = """', 1)[1].split('"""', 1)[0]


PLAN = 'Youth Service, Tuesday December 22 2026, 7:30 PM\n- Main Sermon | Peter Sample "The Light {That} Came"'


def service(minutes=100):
    """A transcript with one segment a minute."""
    return [{"start": m * 60.0, "end": m * 60.0 + 60, "text": f" line {m}"} for m in range(minutes)]


class FakeModels:
    """Stands in for ask_model: answers per (model, step) from a table,
    and records the prompts."""

    def __init__(self, answers):
        self.answers = answers
        self.calls = []

    def __call__(self, model, prompt, schema):
        step = "find" if schema is FIND_SCHEMA else "write"
        self.calls.append((model, step, prompt))
        answer = self.answers.get((model, step))
        if isinstance(answer, Exception):
            raise answer
        if answer is None:
            raise ValueError("Analysis model returned no content")
        return dict(answer)


# Lines 60-89 of `service()`: 1:00:00-1:30:00.
FOUND = {"sermon_found": True, "start_line": 60, "start_quote": "line 60", "end_line": 89, "end_quote": "line 89",
         "preacher": "Peter Sample", "reason": "the Main Sermon"}
# FOUND with its times, as find_problem sees it.
RESOLVED = {**FOUND, "sermon_start": "1:00:00", "sermon_end": "1:30:00"}
WRITTEN = {"title": " The Light That Came ", "description": " Why? Because. Amen. ",
           "chapters": [["1:00:00", "Intro"], ["30:00", "too early"], ["1:10:00", "Main"], ["1:45:00", "too late"]]}


def quietly(fn, *args):
    with contextlib.redirect_stdout(io.StringIO()):
        return fn(*args)


class PlanPromptTests(unittest.TestCase):
    def test_without_a_plan_there_is_no_plan_section(self):
        for plan in [None, "", "   ", 42, ["x"]]:
            with self.subTest(plan=plan):
                prompt = build_prompt("A {plan_section}B {transcript}", "PLAN: {plan}", plan, transcript="t")
                self.assertEqual(prompt, "A B t")

    def test_the_plan_is_capped(self):
        self.assertEqual(len(clean_plan_context("x" * (MAX_PLAN_CONTEXT + 500))), MAX_PLAN_CONTEXT)
        self.assertEqual(clean_plan_context("  plan  "), "plan")
        self.assertIsNone(clean_plan_context(None))

    def test_both_real_prompts_take_the_plan_before_the_transcript(self):
        for name in ["FIND_PROMPT", "WRITE_PROMPT"]:
            with self.subTest(prompt=name):
                prompt = app_prompt(name)
                self.assertLess(prompt.index("{plan_section}"), prompt.index("{transcript}"))

    def test_both_calls_get_the_plan(self):
        models = FakeModels({("a", "find"): FOUND, ("a", "write"): WRITTEN})
        quietly(analyze_in_two_steps, service(), PLAN, models, app_prompt("FIND_PROMPT"), app_prompt("WRITE_PROMPT"), ["a"])
        (_, _, find), (_, _, write) = models.calls
        for prompt in (find, write):
            self.assertIn('Peter Sample "The Light {That} Came"', prompt)
            self.assertLess(prompt.index("Peter Sample"), prompt.index("TRANSCRIPT:"))
        self.assertIn("Main Sermon", find)
        self.assertIn("use it as the YouTube title", write)

    def test_without_a_plan_neither_call_mentions_one(self):
        models = FakeModels({("a", "find"): FOUND, ("a", "write"): WRITTEN})
        quietly(analyze_in_two_steps, service(), None, models, app_prompt("FIND_PROMPT"), app_prompt("WRITE_PROMPT"), ["a"])
        for _, _, prompt in models.calls:
            self.assertNotIn("SERVICE PLAN for this recording", prompt)


class TwoStepTests(unittest.TestCase):
    FIND_T = "find {plan_section}{transcript}"
    WRITE_T = "write {start}-{end} by {preacher} {plan_section}{transcript}"

    def run_steps(self, answers, models=("fast", "strong"), segments=None):
        fake = FakeModels(answers)
        analysis = quietly(analyze_in_two_steps, segments or service(), None, fake, self.FIND_T, self.WRITE_T, list(models))
        return analysis, fake.calls

    def test_find_then_write_in_the_old_shape(self):
        analysis, calls = self.run_steps({("fast", "find"): FOUND, ("fast", "write"): WRITTEN})
        self.assertEqual([(m, s) for m, s, _ in calls], [("fast", "find"), ("fast", "write")])
        sa = build_response(SEGMENTS, "t", analysis)["sermon_analysis"]
        self.assertEqual(sa, {
            "sermon_start": 3600, "sermon_end": 5400, "title": "The Light That Came",
            "description": "Why? Because. Amen.", "preacher": "Peter Sample",
            "chapters": [{"time": 3600, "title": "Intro"}, {"time": 4200, "title": "Main"}],
        })

    def test_the_write_call_reads_only_the_sermon(self):
        _, calls = self.run_steps({("fast", "find"): FOUND, ("fast", "write"): WRITTEN})
        write = calls[1][2]
        self.assertTrue(write.startswith("write 1:00:00-1:30:00 by Peter Sample "))
        self.assertIn("line 60", write)
        self.assertIn("line 89", write)
        self.assertNotIn("line 59\n", write)
        self.assertNotIn("line 90", write)

    def test_a_bad_find_answer_goes_to_the_next_model(self):
        bad = [
            {**FOUND, "end_line": 50, "end_quote": "line 50"},     # ends before it starts
            {**FOUND, "end_line": 61, "end_quote": "line 61"},     # two minutes long
            {**FOUND, "end_line": 180, "end_quote": None},         # past the recording
            {**FOUND, "start_line": None},
            {**FOUND, "start_line": "60"},                         # not a line number
            ValueError("Analysis model returned no content"),
        ]
        for answer in bad:
            with self.subTest(answer=answer):
                analysis, calls = self.run_steps({("fast", "find"): answer, ("strong", "find"): FOUND,
                                                  ("fast", "write"): WRITTEN})
                self.assertEqual([(m, s) for m, s, _ in calls], [("fast", "find"), ("strong", "find"), ("fast", "write")])
                self.assertEqual(analysis["sermon_start"], "1:00:00")

    def test_no_sermon_is_checked_with_the_stronger_model(self):
        none = {"sermon_found": False, "sermon_start": None, "sermon_end": None, "preacher": None, "reason": "music only"}
        analysis, calls = self.run_steps({("fast", "find"): none, ("strong", "find"): FOUND, ("fast", "write"): WRITTEN})
        self.assertEqual(analysis["sermon_end"], "1:30:00")
        analysis, calls = self.run_steps({("fast", "find"): none, ("strong", "find"): none})
        self.assertEqual([(m, s) for m, s, _ in calls], [("fast", "find"), ("strong", "find")])
        self.assertIs(analysis["sermon_found"], False)
        # The stronger model failing keeps the first "no sermon".
        analysis, _ = self.run_steps({("fast", "find"): none, ("strong", "find"): RuntimeError("502")})
        self.assertEqual(build_response(SEGMENTS, "t", analysis)["sermon_analysis"]["reason"], "music only")

    def test_no_usable_find_answer_fails_the_analysis(self):
        def boom():
            self.run_steps({("fast", "find"): {**FOUND, "end_line": None}, ("strong", "find"): RuntimeError("502")})
        with self.assertRaisesRegex(ValueError, "No usable find answer: RuntimeError: 502"):
            boom()

    def test_a_bad_write_answer_goes_to_the_next_model(self):
        analysis, calls = self.run_steps({("fast", "find"): FOUND, ("fast", "write"): {**WRITTEN, "title": "  "},
                                          ("strong", "write"): {**WRITTEN, "title": "Strong"}})
        self.assertEqual([(m, s) for m, s, _ in calls][-2:], [("fast", "write"), ("strong", "write")])
        self.assertEqual(analysis["title"], "Strong")

    def test_each_call_has_its_own_models(self):
        fake = FakeModels({("strong", "find"): FOUND, ("fast", "write"): WRITTEN})
        quietly(analyze_in_two_steps, service(), None, fake, self.FIND_T, self.WRITE_T, ["strong"], ["fast"])
        self.assertEqual([(m, s) for m, s, _ in fake.calls], [("strong", "find"), ("fast", "write")])

    def test_a_failed_write_keeps_the_cut(self):
        analysis, _ = self.run_steps({("fast", "find"): FOUND})
        sa = build_response(SEGMENTS, "t", analysis)["sermon_analysis"]
        self.assertEqual((sa["sermon_start"], sa["sermon_end"], sa["preacher"]), (3600, 5400, "Peter Sample"))
        self.assertIsNone(sa["title"])
        self.assertIsNone(sa["description"])
        self.assertIsNone(sa["chapters"])

    def test_times_copied_with_brackets_are_read(self):
        self.assertEqual(parse_time_to_seconds("[58:10]"), 3490)
        self.assertEqual(parse_time_to_seconds(" [1:26:02] "), 5162)
        self.assertIsNone(find_problem({**RESOLVED, "sermon_start": "[1:00:00]", "sermon_end": "[1:30:00]"}, 6000))
        self.assertEqual(chapters_within([["[1:00:00]", "Intro"]], 3600, 5400), [["[1:00:00]", "Intro"]])

    def test_the_cut_ends_at_music_late_in_the_sermon(self):
        # The sermon runs 1:00:00-1:30:00 by the model; three minutes of music
        # start at 1:25:00 and someone else prays after it.
        segs = service(85) + [{"start": 85 * 60.0, "end": 88 * 60.0, "text": " Amen"}] + \
            [{"start": m * 60.0, "end": m * 60.0 + 59, "text": f" line {m}"} for m in range(88, 100)]
        self.assertEqual(end_before_music(segs, 3600, 5400), 85 * 60 + 1)
        fake = FakeModels({("a", "find"): FOUND, ("a", "write"): WRITTEN})
        analysis = quietly(analyze_in_two_steps, segs, None, fake, self.FIND_T, self.WRITE_T, ["a"])
        self.assertEqual(analysis["sermon_end"], "1:25:01")
        self.assertTrue(fake.calls[1][2].startswith("write 1:00:00-1:25:01"))

    def test_music_early_in_the_sermon_or_short_pauses_do_not_end_it(self):
        segs = service(70) + [{"start": 70 * 60.0, "end": 72 * 60.0, "text": " video"}] + \
            [{"start": m * 60.0, "end": m * 60.0 + 59, "text": f" line {m}"} for m in range(72, 100)]
        self.assertEqual(end_before_music(segs, 3600, 5400), 5400)  # at 1:10, in the first third
        segs = service(85) + [{"start": 85 * 60.0, "end": 85 * 60.0 + 50, "text": " Amen"}] + \
            [{"start": m * 60.0 + 50, "end": m * 60.0 + 59, "text": f" line {m}"} for m in range(85, 100)]
        self.assertEqual(end_before_music(segs, 3600, 5400), 5400)  # under a minute

    def test_the_numbered_transcript_has_lines_markers_and_the_time_every_five_minutes(self):
        segs = [{"start": 0.0, "end": 4.0, "text": " Good evening"},
                {"start": 4.0, "end": 8.0, "text": " Heavenly Father"},
                {"start": 190.0, "end": 194.0, "text": " Amen"},
                {"start": 300.0, "end": 305.0, "text": " Let's open our Bibles"}]
        self.assertEqual(format_numbered_transcript(segs).splitlines(), [
            "— 0:00 —",
            "L0 | Good evening",
            "L1 | Heavenly Father",
            "[… about 3 min with little or no speech, probably music …]",
            "L2 | Amen",
            "[… about 2 min with little or no speech, probably music …]",
            "— 0:05 —",
            "L3 | Let's open our Bibles",
        ])
        self.assertNotIn("0:03:10", format_numbered_transcript(segs))

    def test_the_times_come_from_the_lines_the_quotes_point_to(self):
        segs = [{"start": i * 8.0, "end": i * 8.0 + 8, "text": t} for i, t in enumerate([
            " teaching teaching teaching", " and that is the message", " let's pray lord heavenly father",
            " we thank you my god", " for we give you all the glory", " all the praise and all the honor",
            " and everyone said amen amen", " you may be seated good evening", " needs and thanksgivings"])]
        found = {"sermon_found": True, "start_line": 0, "start_quote": "teaching teaching teaching",
                 "end_line": 3, "end_quote": "And everyone said, Amen. Amen.", "preacher": None, "reason": "x"}
        # The model's end line is three lines early (the 2-minute slip, in
        # lines); its quote is on line 6, which ends at 56 s.
        r = quietly(resolve_lines, found, segs)
        self.assertEqual((r["start_line"], r["end_line"]), (0, 6))
        self.assertEqual((r["sermon_start"], r["sermon_end"]), ("0:00:00", "0:00:56"))
        # A quote that isn't there keeps the model's line.
        r = quietly(resolve_lines, {**found, "end_quote": "something nobody said here"}, segs)
        self.assertEqual((r["end_line"], r["sermon_end"]), (3, "0:00:32"))
        # Too far away to be the same moment: kept too.
        far = segs + [{"start": 100.0 + i, "end": 101.0 + i, "text": " filler words"} for i in range(60)]
        self.assertIsNone(locate_quote(far, "and everyone said amen amen", 50, "end"))
        # Out of range or not a number: no time.
        for bad in [99, -1, "3", True, None]:
            self.assertIsNone(quietly(resolve_lines, {**found, "end_line": bad}, segs)["sermon_end"], bad)

    def test_a_repeated_quote_is_taken_nearest_the_models_line(self):
        segs = [{"start": i * 5.0, "end": i * 5.0 + 5, "text": " amen amen"} for i in range(30)]
        self.assertEqual(locate_quote(segs, "amen amen", 17, "end"), 17)
        self.assertEqual(locate_quote(segs, "Amen, amen!", 3, "start"), 3)
        # A quote running across two lines ends on the second.
        segs = [{"start": 0.0, "end": 5, "text": " in the name of the"}, {"start": 5.0, "end": 9, "text": " father son and spirit amen"}]
        self.assertEqual(locate_quote(segs, "in the name of the father son and spirit amen", 0, "end"), 1)
        self.assertEqual(locate_quote(segs, "in the name of the father son", 1, "start"), 0)

    def test_find_problems(self):
        self.assertIsNone(find_problem(RESOLVED, 6000))
        self.assertIsNone(find_problem({"sermon_found": False}, 6000))
        self.assertIn("only", find_problem({**RESOLVED, "sermon_end": "1:04:59"}, 6000))
        self.assertIsNone(find_problem({**RESOLVED, "sermon_end": "1:05:00"}, 6000))
        self.assertEqual(MIN_SERMON_SECONDS, 300)
        # A minute past the last segment is fine (the end of its speech).
        self.assertIsNone(find_problem({**RESOLVED, "sermon_end": "1:40:59"}, 6000))

    def test_chapters_outside_the_sermon_are_dropped(self):
        self.assertEqual(chapters_within([["59:40", "a"], ["59:20", "b"], ["1:29:59", "c"], ["1:30:00", "d"], "x", ["?", "e"]], 3600, 5400),
                         [["59:40", "a"], ["1:29:59", "c"]])
        self.assertIsNone(chapters_within(None, 0, 1))
        self.assertIsNone(chapters_within([["9:00", "late"]], 0, 60))

    def test_schemas_are_strict(self):
        for schema in (FIND_SCHEMA, WRITE_SCHEMA):
            inner = schema["json_schema"]["schema"]
            self.assertTrue(schema["json_schema"]["strict"])
            self.assertEqual(sorted(inner["required"]), sorted(inner["properties"]))
            self.assertFalse(inner["additionalProperties"])


class RunAnalysisSafelyTests(unittest.TestCase):
    def quiet(self, *args):
        with contextlib.redirect_stdout(io.StringIO()), \
                contextlib.redirect_stderr(io.StringIO()):
            return run_analysis_safely(*args)

    def test_success(self):
        analysis, error = self.quiet(lambda segs: {"sermon_found": True, "n": len(segs)},
                                     SEGMENTS)
        self.assertEqual(analysis, {"sermon_found": True, "n": 1})
        self.assertIsNone(error)

    def test_failure_keeps_transcript(self):
        def fake_analyze(segments):
            raise RuntimeError("OpenRouter 502")

        analysis, error = self.quiet(fake_analyze, SEGMENTS)
        self.assertIsNone(analysis)
        self.assertIn("OpenRouter 502", error)

        body = build_response(SEGMENTS, " Good morning.", analysis, error)
        self.assertTrue(body["success"])
        self.assertEqual(body["segments"], SEGMENTS)
        self.assertEqual(body["text"], " Good morning.")
        self.assertIsNone(body["sermon_analysis"])
        self.assertIn("OpenRouter 502", body["analysis_error"])

    def test_none_content_path(self):
        # Mirrors app.analyze: the model returns content=None.
        analysis, error = self.quiet(lambda segs: parse_analysis(None), SEGMENTS)
        self.assertIsNone(analysis)
        self.assertIn("no content", error)

    def test_client_timeout_keeps_transcript(self):
        class APITimeoutError(TimeoutError):
            """Stands in for openai.APITimeoutError."""

        def fake_analyze(segments):
            raise APITimeoutError("Request timed out.")

        analysis, error = self.quiet(fake_analyze, SEGMENTS)
        self.assertIsNone(analysis)
        self.assertIn("APITimeoutError", error)
        self.assertIn("timed out", error)

        body = build_response(SEGMENTS, " Good morning.", analysis, error)
        self.assertTrue(body["success"])
        self.assertEqual(body["segments"], SEGMENTS)
        self.assertEqual(body["text"], " Good morning.")
        self.assertIsNone(body["sermon_analysis"])
        self.assertIn("timed out", body["analysis_error"])

    def test_non_dict_result_is_failure(self):
        analysis, error = self.quiet(lambda segs: None, SEGMENTS)
        self.assertIsNone(analysis)
        self.assertIsNotNone(error)


class OpenRouterClientTests(unittest.TestCase):
    def test_timeout_and_retries(self):
        kwargs = openrouter_client_kwargs("key")
        self.assertEqual(kwargs["timeout"], 120)
        self.assertEqual(kwargs["max_retries"], 1)
        self.assertEqual(OPENROUTER_TIMEOUT_SECONDS, 120)
        self.assertEqual(OPENROUTER_MAX_RETRIES, 1)
        self.assertEqual(kwargs["api_key"], "key")
        self.assertEqual(kwargs["base_url"], "https://openrouter.ai/api/v1")


class BodyCapTests(unittest.TestCase):
    class Chunks:
        """Async iterable of chunks that records how many were pulled."""

        def __init__(self, chunks):
            self.chunks = list(chunks)
            self.pulled = 0

        def __aiter__(self):
            return self

        async def __anext__(self):
            if self.pulled >= len(self.chunks):
                raise StopAsyncIteration
            self.pulled += 1
            return self.chunks[self.pulled - 1]

    def read(self, content_length, chunks, cap):
        return asyncio.run(read_body_capped(content_length, chunks, cap))

    def test_default_cap_is_about_300_mb(self):
        self.assertEqual(MAX_BODY_BYTES, 300 * 1024 * 1024)

    def test_content_length_over_cap_rejected_before_reading(self):
        chunks = self.Chunks([b"x"])
        with self.assertRaises(BodyTooLarge):
            self.read("101", chunks, 100)
        self.assertEqual(chunks.pulled, 0)
        with self.assertRaises(BodyTooLarge):
            asyncio.run(read_body_capped(str(MAX_BODY_BYTES + 1), self.Chunks([])))

    def test_streamed_over_cap_without_content_length(self):
        chunks = self.Chunks([b"a" * 40] * 10)
        with self.assertRaises(BodyTooLarge):
            self.read(None, chunks, 100)
        self.assertEqual(chunks.pulled, 3)  # stopped once past the cap

    def test_streamed_over_cap_with_lying_content_length(self):
        with self.assertRaises(BodyTooLarge):
            self.read("10", self.Chunks([b"a" * 60, b"a" * 60]), 100)

    def test_under_cap(self):
        self.assertEqual(self.read(None, self.Chunks([b'{"a"', b"", b": 1}"]), 100),
                         b'{"a": 1}')
        self.assertEqual(self.read("100", self.Chunks([b"a" * 100]), 100), b"a" * 100)
        self.assertEqual(self.read("0", self.Chunks([]), 100), b"")

    def test_declared_length(self):
        self.assertEqual(declared_length("42"), 42)
        self.assertEqual(declared_length(" 7 "), 7)
        for value in [None, "", "abc", "-1", "1.5"]:
            with self.subTest(value=value):
                self.assertIsNone(declared_length(value))


if __name__ == "__main__":
    unittest.main()
