"""Voice TTS completion means a whole output WAV and never replaces existing output.

Code: projects/voice/adapters/irodori-tts-mlx.py `write_wav`; projects/voice/src/cascade.rs `cpt.voice-tts-stream/1`
Property: when a worker prints the completion line, the output path holds the whole new WAV; an output that already existed is never replaced, even when another writer takes the name after the worker's first look
Result: holds in all 9 states with an empty output path and all 2 states with an existing output. Printing completion before publishing gives a 3-step counterexample, and replacing an existing output gives a 3-step counterexample

The host reads the WAV only after the worker's completion line. The worker writes a
temporary file, publishes it at the output path, and only then prints the completion.
Publishing is an atomic create, even when another writer takes the output name after
the worker's first look. A worker may instead print one error line; the model's
failed state covers that outcome and it is not a completion. Known-bad: printing
completion before publishing; replacing an existing output.

Limits: publishing the temporary file at the output path is treated as an atomic create
that never replaces an existing name. Filesystem crashes, permissions on the output
parent directory, and a reader that does not wait for the completion line are outside
this model.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402


def output_model(ordered=True, exclusive=True, initial="none"):
    # state: (output, temporary, pc, completion_sent, another_writer_acted)
    init = (initial, "none", "inspect", False, initial != "none")

    def actions(s):
        output, temporary, pc, done, external = s
        out = []
        if output == "none" and not external and pc not in ("failed", "end"):
            out.append(("another writer creates its own output", ("old", temporary, pc, done, True)))
        if pc == "inspect":
            if output != "none":
                action = "refuses it" if exclusive else "continues"
                next_pc = "failed" if exclusive else "write"
                out.append((f"the first look sees an existing output and {action}", (output, temporary, next_pc, done, external)))
            else:
                out.append(("the output path is free at the first look", (output, temporary, "write", done, external)))
        elif pc == "write":
            next_pc = "publish" if ordered else "report"
            out.append(("write the whole WAV to a temporary file", (output, "new", next_pc, done, external)))
        elif pc == "publish":
            next_pc = "report" if ordered else "end"
            if output != "none" and exclusive:
                out.append(("the atomic create sees an existing output and refuses it", (output, "none", "failed", done, external)))
            elif output != "none":
                out.append(("replace the existing output", ("new", "none", next_pc, done, external)))
            else:
                out.append(("link the temporary file into the empty output path", ("new", "none", next_pc, done, external)))
        elif pc == "report":
            next_pc = "end" if ordered else "publish"
            out.append(("print the completion line", (output, temporary, next_pc, True, external)))
        return out

    def invariant(s):
        output, _, _, done, external = s
        if external and output == "new":
            return "an existing output was replaced"
        if done and output != "new":
            return "completion was sent before the whole output WAV was there"
        return None

    return init, actions, invariant


if __name__ == "__main__":
    ok = True
    print("voice TTS output: completion means the whole WAV; existing output stays")
    ok &= report("fixed, empty output path", check(*output_model(initial="none")))
    ok &= report("fixed, existing output path", check(*output_model(initial="old")))
    ok &= not report("the completion line before publishing (expect a counterexample)", check(*output_model(ordered=False, initial="none")))
    ok &= not report("replacing an existing output (expect a counterexample)", check(*output_model(exclusive=False, initial="old")))
    sys.exit(0 if ok else 1)
