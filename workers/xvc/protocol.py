import json
import os
import struct
from dataclasses import dataclass, replace
from enum import IntEnum
from typing import BinaryIO

HEADER = struct.Struct("<4sHHIQQQQII")
FIRST_WINDOW = 1


class FrameKind(IntEnum):
    HELLO = 1
    LOAD_MODEL = 2
    LOAD_FEATURES = 3
    WARMUP_STEP = 4
    BEGIN_TURN = 5
    STEP = 6
    DRAIN = 7
    CANCEL_TURN = 8
    SHUTDOWN = 9
    EXTRACT = 10
    READY = 101
    AUDIO = 102
    STEP_DONE = 103
    DRAINED = 104
    CANCELLED = 105
    FEATURES = 106
    ERROR = 127


class ProtocolError(ValueError):
    pass


def isolate_binary_stdout() -> BinaryIO:
    fd = os.dup(1)
    os.dup2(2, 1)
    return os.fdopen(fd, "wb", buffering=0)


def validate(kind: FrameKind, size: int):
    cap = 4096
    if kind in (FrameKind.WARMUP_STEP, FrameKind.STEP, FrameKind.DRAIN, FrameKind.AUDIO, FrameKind.DRAINED):
        cap = 65536
        if size % 2:
            raise ProtocolError("odd_pcm")
    elif kind in (FrameKind.LOAD_FEATURES, FrameKind.FEATURES):
        cap = 4 * 1024 * 1024
    elif kind == FrameKind.EXTRACT:
        cap = 16 * 1024 * 1024
    if size > cap:
        raise ProtocolError("oversize")


@dataclass(frozen=True)
class Frame:
    kind: FrameKind
    worker_epoch: int = 0
    session_epoch: int = 0
    turn_gen: int = 0
    seq: int = 0
    real_samples: int = 0
    flags: int = 0
    payload: bytes = b""

    def reply(self, kind, payload=b"", real_samples=0):
        if isinstance(payload, dict):
            payload = json.dumps(payload, separators=(",", ":")).encode()
        return replace(self, kind=kind, payload=payload, flags=0, real_samples=real_samples)

    def encode(self):
        validate(self.kind, len(self.payload))
        return (
            HEADER.pack(
                b"SXVC",
                1,
                self.kind,
                len(self.payload),
                self.worker_epoch,
                self.session_epoch,
                self.turn_gen,
                self.seq,
                self.real_samples,
                self.flags,
            )
            + self.payload
        )


def exact(stream, size):
    data = bytearray()
    while len(data) < size:
        part = stream.read(size - len(data))
        if not part:
            raise ProtocolError("truncated")
        data.extend(part)
    return bytes(data)


def read_frame(stream: BinaryIO) -> Frame | None:
    first = stream.read(1)
    if not first:
        return None
    magic, version, k, size, *ids = HEADER.unpack(first + exact(stream, HEADER.size - 1))
    if magic != b"SXVC" or version != 1:
        raise ProtocolError("bad_header")
    try:
        kind = FrameKind(k)
    except ValueError as e:
        raise ProtocolError("unknown_kind") from e
    validate(kind, size)
    return Frame(kind, *ids, exact(stream, size))


def write_frame(stream, frame):
    data = memoryview(frame.encode())
    while data:
        count = stream.write(data)
        if not count:
            raise BrokenPipeError
        data = data[count:]
    stream.flush()
