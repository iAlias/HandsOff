"""HTTP adapter for a loaded VLX-Decide model."""

from threading import Lock
from time import perf_counter_ns
from typing import Protocol

from fastapi import FastAPI, HTTPException
from fastapi.exceptions import RequestValidationError
from fastapi.responses import JSONResponse
from PIL import Image
from pydantic import ValidationError

from .contract import Check, NativeCheck, Result, Usage, record


class Decider(Protocol):
    def decide(self, record: dict) -> dict: ...


def create_app(model: Decider) -> FastAPI:
    app = FastAPI(title="HandsOff SystemOne")
    lock = Lock()

    @app.exception_handler(RequestValidationError)
    async def invalid_request(request, exc):
        # FastAPI's default error body can include the full submitted screenshots.
        errors = [{"loc": e["loc"], "msg": e["msg"]} for e in exc.errors()]
        return JSONResponse(status_code=422, content={"detail": errors})

    @app.get("/healthz")
    async def health() -> dict[str, str]:
        return {"status": "ok"}

    @app.post("/v1/systemone")
    def systemone(check: Check | NativeCheck) -> Result:
        started = perf_counter_ns()
        try:
            inputs = record(check)
        except (ValueError, OSError, Image.DecompressionBombError) as exc:
            raise HTTPException(422, "Invalid before or after image") from exc
        try:
            with lock:
                answers = model.decide(inputs)
        except (ValueError, RuntimeError, OSError) as exc:
            raise HTTPException(503, "Verification failed") from exc
        elapsed_ms = (perf_counter_ns() - started) / 1_000_000
        try:
            return Result(answers=answers, usage=Usage(latency_ms=elapsed_ms))
        except ValidationError as exc:
            raise HTTPException(502, "Invalid verifier response") from exc

    return app
