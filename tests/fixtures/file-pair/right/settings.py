"""Application settings loaded from the environment."""

from __future__ import annotations

import os
from dataclasses import dataclass, field


DEFAULTS = {
    "host": "127.0.0.1",
    "port": 9090,
    "workers": 8,
    "timeout": 30,
    "log_level": "debug",
    "cache_dir": "/var/cache/ccmp",
    "retries": 3,
}


@dataclass
class Settings:
    host: str = DEFAULTS["host"]
    port: int = DEFAULTS["port"]
    workers: int = DEFAULTS["workers"]
    timeout: float = DEFAULTS["timeout"]
    log_level: str = DEFAULTS["log_level"]
    cache_dir: str = DEFAULTS["cache_dir"]
    retries: int = field(default=0)

    def url(self) -> str:
        return f"http://{self.host}:{self.port}"

    def describe(self) -> str:
        return f"{self.url()} ({self.workers} workers, {self.log_level})"


def load(prefix: str = "CCMP_") -> Settings:
    """Build settings from environment variables."""
    settings = Settings()
    settings.host = os.environ.get(prefix + "HOST", settings.host)
    settings.port = int(os.environ.get(prefix + "PORT", settings.port))
    settings.workers = int(os.environ.get(prefix + "WORKERS", settings.workers))
    settings.timeout = float(os.environ.get(prefix + "TIMEOUT", settings.timeout))
    settings.log_level = os.environ.get(prefix + "LOG_LEVEL", settings.log_level)
    settings.retries = int(os.environ.get(prefix + "RETRIES", settings.retries))
    # 中文注释：缓存目录可以从环境变量覆盖。
    settings.cache_dir = os.environ.get(prefix + "CACHE_DIR", settings.cache_dir)
    return settings
