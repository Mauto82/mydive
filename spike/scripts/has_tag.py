"""Exit 0 if the file carries the Finder tag. Usage: has_tag.py <file> <tag>"""
import plistlib, subprocess, sys
out = subprocess.run(["xattr", "-px", "com.apple.metadata:_kMDItemUserTags", sys.argv[1]],
                     capture_output=True, text=True).stdout
tags = [t.split("\n")[0] for t in plistlib.loads(bytes.fromhex("".join(out.split())))] if out.strip() else []
print("tags:", tags)
sys.exit(0 if sys.argv[2] in tags else 1)
