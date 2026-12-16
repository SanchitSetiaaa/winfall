"""input.audio.end hold (Winfall): transcribe only, so the person sees the
text before anything is planned or shared with the model."""

import asyncio

from test_server import HEADER, client, send, until


def voiced(n):
    return b"\x00\x10\x00\xf0" * (n // 4)


def test_hold_returns_the_transcript_and_starts_no_task():
    async def run():
        async with client() as (ws, s):
            await ws.send(HEADER.pack(2, 0, 1) + voiced(160))
            await send(ws, "input.audio.end", hold=True)
            said = await until(ws, "live.transcript")
            assert said == {"role": "user", "text": "search", "final": True}, said
            await asyncio.sleep(0.1)
            assert s.current is None and not s.tasks.list(), "nothing started"
            # Sending the text the person kept starts the task as typed.
            await send(ws, "input.text.append", text=said["text"])
            await until(ws, "task.updated", title="search")

    asyncio.run(run())


def test_hold_with_silence_says_no_speech_and_without_hold_a_task_starts():
    async def run():
        async with client() as (ws, s):
            await ws.send(HEADER.pack(2, 0, 1) + b"\x00\x00" * 800)
            await send(ws, "input.audio.end", hold=True)
            err = await until(ws, "error")
            assert err["code"] == "audio", err
            await ws.send(HEADER.pack(2, 0, 2) + voiced(160))
            await send(ws, "input.audio.end")
            await until(ws, "task.updated", title="search")

    asyncio.run(run())
