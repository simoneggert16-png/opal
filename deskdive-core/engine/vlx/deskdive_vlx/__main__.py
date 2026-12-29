"""Serve a trusted, local VLX-Decide checkpoint on loopback."""

import argparse
from pathlib import Path

import uvicorn

from . import create_app


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--model-dir", type=Path, required=True)
    parser.add_argument("--device", required=True, help="Inference device, e.g. cuda:0")
    parser.add_argument("--port", type=int, default=8000)
    parser.add_argument(
        "--trust-remote-code",
        action="store_true",
        default=False,
        help="Allow executing custom Python code from the local model snapshot.",
    )
    args = parser.parse_args()
    if not args.model_dir.is_dir():
        parser.error("--model-dir must be a local VLX-Decide snapshot")

    from transformers import AutoModel

    model = AutoModel.from_pretrained(
        str(args.model_dir.resolve()),
        local_files_only=True,
        trust_remote_code=args.trust_remote_code,
        verify="full",
        device=args.device,
    )
    uvicorn.run(create_app(model), host="127.0.0.1", port=args.port, ws="none")


if __name__ == "__main__":
    main()
