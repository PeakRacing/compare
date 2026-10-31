SETTINGS = {
    "host": "127.0.0.1",
    "port": 9000,
    "workers": 8,
    "log_level": "info",
}

LOCAL_ONLY = True


def connect():
    return "tcp://127.0.0.1:9000"
