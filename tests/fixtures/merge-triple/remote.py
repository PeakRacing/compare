SETTINGS = {
    "host": "127.0.0.1",
    "port": 9100,
    "workers": 4,
    "log_level": "debug",
}

REMOTE_ONLY = True


def connect():
    return "tcp://127.0.0.1:9100"
