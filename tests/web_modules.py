"""Run the deterministic interface tests of the modules in web/ with Node, or with the one Playwright ships."""
from pathlib import Path
import shutil
import subprocess as sp


def main():
    node = shutil.which("node")
    if not node:
        import playwright

        node = Path(playwright.__file__).parent / "driver" / "node"
    tests = sorted(Path(__file__).parent.glob("web_modules_*.mjs"))
    sp.run([node, "--test", "--test-reporter=dot", *tests], check=True)


if __name__ == "__main__":
    main()
