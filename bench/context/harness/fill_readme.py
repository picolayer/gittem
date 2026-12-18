"""Replace the <!-- TABLES --> … <!-- END --> block of README.md with summarize.py's output."""
import re, subprocess, sys
from pathlib import Path
root = Path(sys.argv[1])
tables = subprocess.run([sys.executable, str(root / "harness/summarize.py"), str(root / "results")], capture_output=True, text=True, check=True).stdout
readme = root / "README.md"
s = readme.read_text()
s = re.sub(r"<!-- TABLES -->.*?<!-- END -->", lambda m: "<!-- TABLES -->\n" + tables.strip() + "\n<!-- END -->", s, flags=re.S)
readme.write_text(s)
print("ok", len(tables))
