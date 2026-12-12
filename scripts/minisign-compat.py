#!/usr/bin/env python3
"""What the test fixtures need from minisign 0.11, 0.12 and 2.0.0.

minisign 2.0.0 generates a post-quantum SLH-DSA key pair by default and writes
<file>.minisig2, where 0.11 and 0.12 generate Ed25519 keys and write
<file>.minisig. Passing -E asks 2.0.0 for an Ed25519 key, and 0.11 and 0.12 do
not know that flag, so it is passed only when `minisign -h` lists it. An
explicit -x <file>.minisig is understood by every release and pins the name.
"""

import re
import subprocess


def ed25519_flag(help_text):
    """True when this usage text lists -E, as minisign 2.0.0 and newer do.

    0.11 and 0.12 list -H and -x but no -E, and reject the flag.
    """
    return re.search(r"(?<![\w-])-E(?![\w-])", help_text) is not None


def generate_args():
    """The extra `minisign -G` arguments needed for the fixtures' Ed25519 key."""
    # 0.11 and 0.12 exit 2 and print the usage on stderr; 2.0.0 exits 0 and
    # prints it too, so read both streams rather than assume one.
    result = subprocess.run(["minisign", "-h"], capture_output=True, text=True)
    return ["-E"] if ed25519_flag(result.stdout + result.stderr) else []


if __name__ == "__main__":
    # The release workflow needs the same optional flag for its throwaway key.
    print(*generate_args())
