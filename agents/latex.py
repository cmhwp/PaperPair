"""Run LuaLaTeX in the existing Windows low-integrity job.

Luaotfload opens resolved TeX Live paths through Lua I/O. With openin_any=p,
Kpathsea needs the distribution prefix for those absolute paths. Only grant
that prefix inside the restricted job, which cannot write to the installation.
"""

import os
from pathlib import Path
import shutil
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
from restricted import launch


def main():
    if sys.argv[1] == "--prepare":
        # Grant the owner access to label this new directory, even when the
        # parent temporary directory has restricted inherited permissions.
        os.mkdir(sys.argv[2], mode=0o700)
        return 0
    work = Path(sys.argv.pop(1)).resolve(strict=True)
    latexmk = shutil.which("latexmk.exe")
    if not latexmk:
        raise RuntimeError("未安装 latexmk.exe")
    kpse = Path(latexmk).with_name("kpsewhich.exe")
    dist = subprocess.check_output([kpse, "-var-value=TEXMFDIST"], text=True).strip()
    if not Path(dist).is_absolute() or not Path(dist, "tex").is_dir():
        raise RuntimeError("未找到 TeX Live 系统宏包目录")
    # TeX Live for Windows uses lowercase drive letters in resolved paths.
    dist = dist[:1].lower() + dist[1:].replace("\\", "/")
    os.environ["TEXMFOUTPUT.lualatex"] = dist
    os.environ["TEXMFOUTPUT_lualatex"] = dist
    sys.argv.insert(1, latexmk)
    return launch(str(work))


if __name__ == "__main__":
    sys.exit(main())
