"""Winfall's Test connection: one free request that lists models or
describes the key, like the Mac app's KeyCheck. No screenshot, no prompt,
nothing billed. The key comes in WINFALL_CHECK_KEY (environment only) and is
never printed. Prints one JSON line: {"verdict": ..., "status": ...}.

Run with the brain's own Python (httpx ships with it):
    python -I -B keycheck.py <vendor> [model]
"""

import json
import os
import sys

ROUTES = {
    # vendor: (base URL, path, header builder)
    "openai": ("https://api.openai.com/v1", "/models", lambda k: {"Authorization": f"Bearer {k}"}),
    "anthropic": (
        "https://api.anthropic.com/v1",
        "/models",
        lambda k: {"x-api-key": k, "anthropic-version": "2023-06-01"},
    ),
    "gemini": ("https://generativelanguage.googleapis.com/v1beta", "/models", lambda k: {"x-goog-api-key": k}),
    "openrouter": ("https://openrouter.ai/api/v1", "/key", lambda k: {"Authorization": f"Bearer {k}"}),
    "deepseek": ("https://api.deepseek.com", "/models", lambda k: {"Authorization": f"Bearer {k}"}),
    "vercel": ("https://ai-gateway.vercel.sh/v1", "/models", lambda k: {"Authorization": f"Bearer {k}"}),
}
OLLAMA = "http://127.0.0.1:11434"


def verdict(status: int) -> str:
    if 200 <= status < 300:
        return "valid"
    if status in (401, 403):
        return "refused"
    if status in (402, 429):
        return "limited"
    return "unreachable"


def main(argv: list[str]) -> int:
    import httpx

    vendor = argv[1] if len(argv) > 1 else ""
    model = argv[2] if len(argv) > 2 else ""
    try:
        if vendor == "ollama":
            r = httpx.get(OLLAMA + "/api/tags", timeout=5)
            names = [m.get("name", "") for m in r.json().get("models", [])] if r.status_code == 200 else []
            if r.status_code != 200:
                out = {"verdict": "unreachable", "status": r.status_code}
            elif model and not any(n == model or n.split(":")[0] == model for n in names):
                out = {"verdict": "no-model", "status": 200}
            else:
                out = {"verdict": "valid", "status": 200}
        elif vendor in ROUTES:
            key = os.environ.get("WINFALL_CHECK_KEY", "")
            if not key:
                out = {"verdict": "no-key", "status": 0}
            else:
                base, path, headers = ROUTES[vendor]
                r = httpx.get(base + path, headers=headers(key), timeout=10, follow_redirects=False)
                out = {"verdict": verdict(r.status_code), "status": r.status_code}
        else:
            out = {"verdict": "unknown", "status": 0}
    except httpx.ConnectError:
        out = {"verdict": "offline", "status": 0}
    except httpx.TimeoutException:
        out = {"verdict": "unreachable", "status": 0}
    except Exception as exc:  # never echo the key: only the error's type
        out = {"verdict": "unreachable", "status": 0, "error": type(exc).__name__}
    print(json.dumps(out))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
