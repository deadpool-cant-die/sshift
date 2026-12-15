"""Predict committed printable input only. Transport always sends the original bytes."""

import re

ENGLISH = re.compile("[ -~]+")
KOREAN = re.compile("[ -~ㄱ-ㅣ가-힣]+")
PROFILES = {"en": ENGLISH, "ko": KOREAN, "auto": KOREAN}


def width(text):
    if text.isascii():
        return len(text)
    return len(text) + sum(not c.isascii() for c in text)
