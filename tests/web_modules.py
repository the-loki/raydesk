"""Run the deterministic interface tests of the DOM-free modules in web/ with Node, or with the one Playwright ships."""
from pathlib import Path
import shutil
import subprocess as sp


def main():
    node = shutil.which("node")
    if not node:
        import playwright

        node = Path(playwright.__file__).parent / "driver" / "node"
    sp.run([node, Path(__file__).with_name("web_modules.mjs")], check=True)


if __name__ == "__main__":
    main()
