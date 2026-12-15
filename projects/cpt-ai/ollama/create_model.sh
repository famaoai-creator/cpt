#!/bin/sh
set -eu

if [ "$#" -lt 1 ]; then
    echo "Usage: $0 <path-to-model.gguf> [ollama-model-name]" >&2
    exit 2
fi

GGUF_PATH="$1"
MODEL_NAME="${2:-cpt-ops}"
SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
OUT_MODELFILE="$SCRIPT_DIR/Modelfile.generated"

if [ ! -f "$GGUF_PATH" ]; then
    echo "Error: GGUF file not found: $GGUF_PATH" >&2
    exit 1
fi

ABS_GGUF="$(CDPATH= cd -- "$(dirname -- "$GGUF_PATH")" && pwd)/$(basename -- "$GGUF_PATH")"

# Prefer Ollama's installed qwen3.5:4b TEMPLATE/RENDERER/PARSER if available,
# otherwise fall back to our verified Go-template Modelfile.template.
if command -v ollama >/dev/null 2>&1 && ollama show --modelfile qwen3.5:4b >/dev/null 2>&1; then
    {
        echo "FROM $ABS_GGUF"
        echo "PARAMETER temperature 0.2"
        echo "PARAMETER top_p 0.85"
        echo "PARAMETER num_ctx 8192"
        ollama show --modelfile qwen3.5:4b | awk '
            /^FROM / { next }
            /^PARAMETER / { next }
            { print }
        '
    } > "$OUT_MODELFILE"
    echo "Generated $OUT_MODELFILE (reusing template/renderer from qwen3.5:4b)"
else
    /opt/homebrew/bin/python3 - "$SCRIPT_DIR/Modelfile.template" "$ABS_GGUF" "$OUT_MODELFILE" <<'PY'
import sys
from pathlib import Path
tmpl = Path(sys.argv[1]).read_text(encoding="utf-8")
Path(sys.argv[3]).write_text(tmpl.replace("{{GGUF_PATH}}", sys.argv[2]), encoding="utf-8")
PY
    echo "Generated $OUT_MODELFILE from Modelfile.template"
fi

ollama create "$MODEL_NAME" -f "$OUT_MODELFILE"
echo "Created Ollama model: $MODEL_NAME"
echo "Run with: /opt/homebrew/bin/python3 $SCRIPT_DIR/../cpt_ai/runner.py --model $MODEL_NAME"
