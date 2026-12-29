"""
Opal Built-in Local Offline Whisper Worker (faster-whisper, 100% on-device, $0.00).
Keeps the selected Whisper model warm in memory over stdin/stdout JSON lines so
subsequent dictations transcribe in sub-second latency with zero cloud calls.
"""
import argparse
import json
import sys


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--model", default="small")
    args = parser.parse_args()

    try:
        from faster_whisper import WhisperModel
        model = WhisperModel(args.model, device="cpu", compute_type="int8")
        print(json.dumps({"status": "ready", "model": args.model}), flush=True)
    except Exception as exc:
        print(json.dumps({"status": "error", "error": f"faster-whisper load failed: {exc}"}), flush=True)
        for _ in sys.stdin:
            print(json.dumps({"error": f"faster-whisper unavailable: {exc}"}), flush=True)
        return

    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            req = json.loads(line)
            wav_path = req.get("wav_path", "")
            vocab = req.get("vocab", "")
            lang = req.get("language") or None
            segments, info = model.transcribe(
                wav_path,
                beam_size=2,
                vad_filter=True,
                language=lang,
                initial_prompt=vocab[:400] if vocab else None,
            )
            text = " ".join(seg.text.strip() for seg in segments).strip()
            detected = getattr(info, "language", "") or ""
            print(json.dumps({"text": text, "language": detected}, ensure_ascii=False), flush=True)
        except Exception as exc:
            print(json.dumps({"error": str(exc)}, ensure_ascii=False), flush=True)


if __name__ == "__main__":
    main()
