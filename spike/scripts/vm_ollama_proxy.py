"""Forward 192.168.64.1:11434 (Tart VM network only) to the host's Ollama on 127.0.0.1:11434."""
import asyncio

LISTEN = ("192.168.64.1", 11434)
TARGET = ("127.0.0.1", 11434)

async def pipe(r, w):
    try:
        while data := await r.read(65536):
            w.write(data)
            await w.drain()
    finally:
        w.close()

async def handle(cr, cw):
    sr, sw = await asyncio.open_connection(*TARGET)
    await asyncio.gather(pipe(cr, sw), pipe(sr, cw), return_exceptions=True)

async def main():
    srv = await asyncio.start_server(handle, *LISTEN)
    print("forwarding", LISTEN, "->", TARGET, flush=True)
    async with srv:
        await srv.serve_forever()

asyncio.run(main())
