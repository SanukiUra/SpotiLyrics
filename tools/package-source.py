"""Build a standalone distribution from a list of redistributable inputs."""
from html.parser import HTMLParser
from pathlib import Path
import re
from stat import S_IFREG
import tomllib
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

ROOT = Path(__file__).resolve().parents[1]
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text("utf-8"))["workspace"]["package"]["version"]
NAME = f"SpotiLyrics-{VERSION}"
OUT = ROOT / "dist" / f"{NAME}-source.zip"
ANDROID = "apps/android"
# Use an explicit list for documentation, captures and Gradle inputs. Avoid
# vendor tools, build output, development screenshots and local signing stores.
inputs = {
    ".github/workflows/spotilyrics.yml", ".gitattributes", ".gitignore", "Cargo.toml", "Cargo.lock",
    "README.md", "README.en.md", "LICENSE",
    "docs/platform-traits.md", "docs/spotilyrics-validation.md",
    "docs/usage.md", "docs/usage.en.md",
    "assets/demo.trans.lrc", "assets/demo.yrc", "assets/sea.svg",
    "assets/spotilyrics.ico", "assets/icon.svg", "assets/banner.svg",
    "assets/screens/linux.png", "assets/screens/linux-portrait.png",
    "assets/screens/windows.png", "assets/screens/macos.png", "assets/screens/android.png",
    "packaging/linux/spotilyrics.desktop", "packaging/windows/SpotiLyrics.nsi",
    "apps/desktop/Info.plist", "apps/desktop/spotilyrics.rc",
    "apps/gnome/spotilyrics@spotilyrics.local/metadata.json",
    "apps/gnome/spotilyrics@spotilyrics.local/extension.js",
}
inputs.update(f"{ANDROID}/{path}" for path in [
    ".gitignore", "build.gradle", "settings.gradle", "gradle.properties",
    "Cargo.toml", "gradlew", "gradlew.bat",
    "gradle/wrapper/gradle-wrapper.jar", "gradle/wrapper/gradle-wrapper.properties",
])
for folder, extensions in {
    "crates": [".toml", ".rs", ".wgsl", ".svg"],
    "apps/desktop": [".toml", ".rs"],
    f"{ANDROID}/src": [".rs", ".kt", ".xml"],
    "tools": [".sh", ".py"],
    "licenses": [".txt"],
}.items():
    for path in (ROOT / folder).rglob("*"):
        if path.suffix in extensions and path.is_file():
            inputs.add(path.relative_to(ROOT).as_posix())
for filename in ["LICENSE.OpenCC", "LICENSE.fmmseg", "NOTICE", "STCharacters.txt",
                 "STPhrases.txt", "TSCharacters.txt", "TSPhrases.txt"]:
    inputs.add(f"crates/spotilyrics-lyrics/data/opencc/{filename}")


class Links(HTMLParser):
    def __init__(self):
        super().__init__()
        self.links = []

    def handle_starttag(self, tag, attrs):
        self.links.extend(v for k, v in attrs if v and k in {"href", "src"})


def check_links(path, text):
    parser = Links()
    parser.feed(text)
    parser.close()
    for link in parser.links + re.findall(r"\]\(([^)]+)\)", text):
        href = link.split("#", 1)[0]
        if not href or href.startswith(("https://", "http://", "mailto:")):
            continue
        target = (path.parent / href).resolve()
        if not target.is_relative_to(ROOT) or target.relative_to(ROOT).as_posix() not in inputs:
            raise SystemExit(f"Missing distribution link in {path.name}: {link}")


def main():
    OUT.parent.mkdir(exist_ok=True)
    temp = OUT.with_suffix(".tmp")
    with ZipFile(temp, "w") as z:
        for name in sorted(inputs):
            path = ROOT / name
            if path.resolve() != path or not path.is_file():
                raise SystemExit(f"Expected a regular file in the source tree: {path}")
            data = path.read_bytes()
            if data.startswith((b"OTTO", b"ttcf", b"wOFF", b"wOF2", b"\0\1\0\0")):
                raise SystemExit(f"Unexpected font data in {name}")
            if name.endswith(".md"):
                check_links(path, data.decode("utf-8"))
            info = ZipInfo(f"{NAME}/{name}")
            info.create_system = 3
            executable = name.endswith((".sh", "/gradlew"))
            info.external_attr = (S_IFREG | (0o755 if executable else 0o644)) << 16
            z.writestr(info, data, compress_type=ZIP_DEFLATED, compresslevel=9)
    with ZipFile(temp) as z:
        if z.testzip() is not None:
            raise SystemExit("ZIP check failed")
    temp.replace(OUT)
    print(OUT, len(inputs), "files")


if __name__ == "__main__":
    main()
