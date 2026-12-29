"""
Opal Built-in Local Offline Whisper Worker (faster-whisper, 100% on-device, $0.00).
Keeps the selected Whisper model warm in memory over stdin/stdout JSON lines so
subsequent dictations transcribe in sub-second latency with zero cloud calls.
"""
import argparse
import json
import os
import sys

ALLOWED_MODELS = {"tiny", "base", "small", "medium", "large-v3", "large-v3-turbo"}


def main():
    if hasattr(sys.stdin, "reconfigure"):
        sys.stdin.reconfigure(encoding="utf-8", errors="replace")
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    if hasattr(sys.stderr, "reconfigure"):
        sys.stderr.reconfigure(encoding="utf-8", errors="replace")

    proto_out = sys.stdout
    sys.stdout = sys.stderr

    def emit(payload: dict):
        proto_out.write(json.dumps(payload, ensure_ascii=False) + "\n")
        proto_out.flush()

    parser = argparse.ArgumentParser()
    parser.add_argument("--model", default="small")
    args = parser.parse_args()

    model_name = (args.model or "").strip().lower()
    if model_name not in ALLOWED_MODELS:
        emit({"status": "error", "error": f"Unsupported Whisper model: {args.model}"})
        sys.exit(1)

    try:
        from faster_whisper import WhisperModel
        model = WhisperModel(model_name, device="cpu", compute_type="int8")
        emit({"status": "ready", "model": model_name})
    except Exception as exc:
        emit({"status": "error", "error": f"faster-whisper load failed: {exc}"})
        sys.exit(1)

    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        req_id = None
        try:
            req = json.loads(line)
            if not isinstance(req, dict):
                emit({"id": None, "error": "Invalid request payload"})
                continue

            req_id = req.get("id")
            wav_path = req.get("wav_path", "")
            if not isinstance(wav_path, str) or not wav_path or not os.path.isfile(wav_path):
                emit({"id": req_id, "error": "Audio WAV file not found"})
                continue

            vocab = req.get("vocab", "")
            if not isinstance(vocab, str):
                vocab = ""

            lang = req.get("language") or None
            if isinstance(lang, str):
                lang = lang.strip()
                if not lang or lang.lower() == "auto":
                    lang = None
                elif lang.lower().startswith("de-"):
                    lang = "de"
            else:
                lang = None

            segments, info = model.transcribe(
                wav_path,
                beam_size=2,
                vad_filter=True,
                language=lang,
                initial_prompt=vocab[:400] if vocab else None,
            )
            text = " ".join(seg.text.strip() for seg in segments).strip()
            detected = getattr(info, "language", "") or ""
            emit({"id": req_id, "text": text, "language": detected})
        except Exception as exc:
            emit({"id": req_id, "error": str(exc)})


if __name__ == "__main__":
    main()
