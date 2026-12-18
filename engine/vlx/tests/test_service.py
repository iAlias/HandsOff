import asyncio
import threading
from base64 import b64encode
from io import BytesIO

import httpx
import pytest
from PIL import Image

from handsoff_vlx import create_app


def request(model, method, path, **kwargs):
    async def send():
        transport = httpx.ASGITransport(app=create_app(model))
        async with httpx.AsyncClient(transport=transport, base_url="http://test") as client:
            return await client.request(method, path, **kwargs)

    return asyncio.run(send())


def test_health_requires_no_inference():
    response = request(object(), "GET", "/healthz")
    assert response.status_code == 200
    assert response.json() == {"status": "ok"}


def image_url(colour, fmt="PNG"):
    buf = BytesIO()
    Image.new("RGB", (12, 8), colour).save(buf, fmt)
    return f"data:image/{fmt.lower()};base64," + b64encode(buf.getvalue()).decode()


@pytest.fixture
def payload():
    return {
        "state": {"goal": "Switch to dark mode"},
        "before": image_url("white"),
        "after": image_url("black", "JPEG"),
        "questions": {
            "effect": {"noul": "Did the background change?"},
            "stop": {"noul": "Is the goal complete?"},
        },
    }


class MockDecider:
    def decide(self, record):
        assert record["state"] == {"goal": "Switch to dark mode"}
        assert record["questions"] == {
            "effect": {"type": "noul", "instructions": "Did the background change?"},
            "stop": {"type": "noul", "instructions": "Is the goal complete?"},
        }
        before, after = record["images"]
        assert before.mode == after.mode == "RGB"
        assert before.getpixel((0, 0)) == (255, 255, 255)
        assert after.getpixel((0, 0)) == (0, 0, 0)
        return {
            "effect": {"type": "noul", "noul": 0.95},
            "stop": {"type": "noul", "noul": 0.25},
        }


def test_systemone_batches_both_questions_on_ordered_rgb_images(payload):
    response = request(MockDecider(), "POST", "/v1/systemone", json=payload)
    assert response.status_code == 200
    body = response.json()
    assert body["answers"]["effect"] == {"type": "noul", "noul": 0.95}
    assert body["answers"]["stop"] == {"type": "noul", "noul": 0.25}
    assert body["usage"]["latency_ms"] > 0


def test_native_systemone_format(payload):
    payload["images"] = [payload.pop("before"), payload.pop("after")]
    payload["questions"] = {
        k: {"type": "noul", "instructions": q["noul"]} for k, q in payload["questions"].items()
    }
    response = request(MockDecider(), "POST", "/v1/systemone", json=payload)
    assert response.status_code == 200
    assert response.json()["answers"]["stop"]["noul"] == 0.25


@pytest.mark.parametrize(("fmt", "mime"), [("JPEG", "jpg"), ("WEBP", "webp")])
def test_image_data_url_formats(payload, fmt, mime):
    payload["before"] = image_url("white", fmt).replace(f"image/{fmt.lower()}", f"image/{mime}")
    response = request(MockDecider(), "POST", "/v1/systemone", json=payload)
    assert response.status_code == 200


def test_health_remains_responsive_during_a_model_call(payload):
    entered = threading.Event()
    release = threading.Event()

    class SlowDecider(MockDecider):
        def decide(self, record):
            entered.set()
            assert release.wait(4)
            return super().decide(record)

    async def run():
        transport = httpx.ASGITransport(app=create_app(SlowDecider()))
        async with httpx.AsyncClient(transport=transport, base_url="http://test") as client:
            task = asyncio.create_task(client.post("/v1/systemone", json=payload))
            try:
                assert await asyncio.to_thread(entered.wait, 2)
                response = await asyncio.wait_for(client.get("/healthz"), 2)
                assert response.status_code == 200
            finally:
                release.set()
            assert (await task).status_code == 200

    asyncio.run(run())


@pytest.mark.parametrize(
    "invalid",
    [
        "https://example.com/screen.jpg",
        "/local/screen.png",
        "data:text/plain;base64,AA==",
        "data:image/jpeg;base64,%%%",
        "data:image/png;base64,",
        "data:image/png;base64,bm90YW5pbWFnZQ==",
        image_url("white").replace("png", "jpeg"),
        image_url("blue", "JPEG")[:-48],
    ],
)
def test_rejects_invalid_images_before_inference(payload, invalid):
    payload["after"] = invalid
    response = request(object(), "POST", "/v1/systemone", json=payload)
    assert response.status_code == 422
    assert "base64," not in response.text


@pytest.mark.parametrize(
    "fields",
    [
        {"state": []},
        {"before": None},
        {"images": ["ambiguous", "extra"]},
        {"questions": {}},
        {"questions": {"effect": {"noul": "Done?"}}},
        {"questions": {"effect": {"noul": " "}, "stop": {"noul": "Done?"}}},
        {"questions": {"effect": {"noul": True}, "stop": {"noul": 0.3}}},
        {
            "questions": {
                "effect": {"type": "choice", "instructions": "Done?"},
                "stop": {"noul": "Done?"},
            }
        },
    ],
)
def test_malformed_requests_do_not_echo_screen_contents(payload, fields):
    response = request(object(), "POST", "/v1/systemone", json=payload | fields)
    assert response.status_code == 422
    assert "base64," not in response.text


def test_bad_json_and_missing_state_are_client_errors(payload):
    response = request(
        object(),
        "POST",
        "/v1/systemone",
        content=b'{"state":',
        headers={"Content-Type": "application/json"},
    )
    assert response.status_code == 422
    del payload["state"]
    response = request(object(), "POST", "/v1/systemone", json=payload)
    assert response.status_code == 422
    assert "base64," not in response.text


@pytest.mark.parametrize("value", [True, -0.01, 1.1, float("nan"), "0.7", None])
def test_invalid_model_output_never_becomes_a_verdict(payload, value):
    class InvalidDecider:
        def decide(self, record):
            return {
                "effect": {"type": "noul", "noul": value},
                "stop": {"type": "noul", "noul": 0.0},
            }

    response = request(InvalidDecider(), "POST", "/v1/systemone", json=payload)
    assert response.status_code == 502
    assert "answers" not in response.json()


def test_backend_failure_is_distinct_from_bad_input(payload):
    class FailingDecider:
        def decide(self, record):
            raise RuntimeError("internal model details")

    response = request(FailingDecider(), "POST", "/v1/systemone", json=payload)
    assert response.status_code == 503
    assert "internal model details" not in response.text
