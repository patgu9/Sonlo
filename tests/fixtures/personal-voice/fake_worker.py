import argparse
import os
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[3]))
from workers.xvc.protocol import HEADER, isolate_binary_stdout
from workers.xvc.protocol import FrameKind as K

out = isolate_binary_stdout()
parser = argparse.ArgumentParser()
for flag in ("env-audit", "hang", "crash", "stray-print", "stderr-flood", "bad-magic", "oversize", "sample-drift"):
    parser.add_argument("--" + flag, action="store_true")
parser.add_argument("--low-consistency", action="store_true")
parser.add_argument("--delay-ms", default="0", help="Comma-separated STEP delays. Last value repeats.")
args = parser.parse_args()
delays = [int(s) / 1000 for s in args.delay_ms.split(",")]
if args.stray_print:
    print("stray", flush=True)
if args.stderr_flood:
    sys.stderr.write("!" * 262144)
    sys.stderr.flush()
if args.bad_magic or args.oversize:
    out.write(
        HEADER.pack(b"JUNK" if args.bad_magic else b"SXVC", 1, 101, 4097 if args.oversize else 0, 0, 0, 0, 0, 0, 0)
    )
    sys.exit()


def main():
    from workers.xvc.worker import IdentityTestAdapter, Worker, serve

    class FakeAdapter(IdentityTestAdapter):
        def extract_features(self, pcm24k_bytes):
            return b"fake-features-v1", 0.2 if args.low_consistency else 0.95

    class FaultWorker(Worker):
        def dispatch(self, f):
            if f.kind == K.HELLO and args.env_audit:
                super().dispatch(f)
                return [
                    f.reply(
                        K.READY,
                        dict(
                            protocol_version=1,
                            model_id="xvc",
                            capabilities=["streaming_vc"],
                            env_keys=sorted(os.environ),
                        ),
                    )
                ]
            if f.kind == K.STEP:
                if args.crash:
                    os._exit(71)
                while args.hang:
                    time.sleep(60)
                time.sleep(delays.pop(0) if len(delays) > 1 else delays[0])
            frames = super().dispatch(f)
            if f.kind in (K.STEP, K.DRAIN):
                pcm = f.payload[: f.real_samples * 2]
                if args.sample_drift and f.kind == K.DRAIN:
                    pcm += b"\0\0"
                return [f.reply(K.AUDIO, pcm, len(pcm) // 2), frames[-1]] if pcm else frames[-1:]
            return frames

    serve(FaultWorker(FakeAdapter()), out)


if __name__ == "__main__":
    main()
