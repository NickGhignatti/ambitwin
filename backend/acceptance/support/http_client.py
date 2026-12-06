import time

import httpx


def wait_until_ready(url: str, retries: int = 20, delay_seconds: float = 2.0) -> None:
    """Polls `url` until it answers 2xx; raises with the last failure seen."""
    last_failure = "no answer"
    for _ in range(retries):
        try:
            response = httpx.get(url, timeout=5.0)
            if response.is_success:
                return
            last_failure = f"answered {response.status_code}"
        except httpx.HTTPError as error:
            last_failure = repr(error)
        time.sleep(delay_seconds)
    raise RuntimeError(f"{url} not ready after {retries} attempts: {last_failure}")
