"""FFprobe zum portablen FFmpeg ergänzen. Nur das geprüfte Programm entpacken."""

import base64
import hashlib
import io
import platform
import sys
import tarfile
import urllib.request
import zipfile
from pathlib import Path


def fetch() -> bytes:
    arch = platform.machine()
    if sys.platform == "linux" and arch == "x86_64":
        url = ("https://files.pythonhosted.org/packages/59/e0/"
               "bc323ac2de7630f6d5dd5f0a2e737fd267a6b02eb904faddc9003b9bb3a7/"
               "ffmpeg_binaries-1.1.0-py3-none-manylinux1_x86_64.whl")
        with urllib.request.urlopen(url, timeout=90) as response:
            data = response.read()
        if hashlib.sha256(data).hexdigest() != "b8a6d67f5895a8a105e25746db3bb3a4d6b76629cde22814f9866fd9af76a399":
            raise ValueError("Prüfsumme des FFprobe-Pakets stimmt nicht")
        with zipfile.ZipFile(io.BytesIO(data)) as archive:
            return archive.read("ffmpeg/binaries/ffprobe")
    if sys.platform != "darwin" or arch not in ("arm64", "x86_64"):
        raise ValueError("Bitte DJQWEN_FFMPEG_SRC mit ffmpeg und ffprobe angeben")
    name, version, digest = {
        "arm64": ("arm64", "5.0.1", "vwNCNjokH8hfkbl6m95zICHwkSzhEvDC3GVBcUp5HX8+4wsX10SP3B+bGur7XUzTIZ4cQpgJmEIAx6TUwRepMg=="),
        "x86_64": ("x64", "5.1.0", "J+YGscZMpQclFg31O4cfVRGmDpkVsQ2fZujoUdMAAYcP0NtqpC49Hs3SWJpBdsGB4VeqOt5TTm1vSZQzs1NkhA=="),
    }[arch]
    url = f"https://registry.npmjs.org/@ffprobe-installer/darwin-{name}/-/darwin-{name}-{version}.tgz"
    with urllib.request.urlopen(url, timeout=90) as response:
        data = response.read()
    if hashlib.sha512(data).digest() != base64.b64decode(digest):
        raise ValueError("Prüfsumme des FFprobe-Pakets stimmt nicht")
    with tarfile.open(fileobj=io.BytesIO(data)) as archive:
        return archive.extractfile("package/ffprobe").read()


if __name__ == "__main__":
    Path(sys.argv[1]).write_bytes(fetch())
