"""Throwaway archive signer and tiny upgrade packages for repository tests."""
from contextlib import contextmanager
from pathlib import Path
import shutil
import subprocess
import tempfile


@contextmanager
def archive_key(home, certificate):
    """Match the certify-only primary and expiring signing-only CI subkey."""
    home.mkdir(mode=0o700)
    password = 'throwaway-package-test-password'
    gpg = ['gpg', '--homedir', str(home), '--batch', '--pinentry-mode', 'loopback', '--passphrase-fd', '0']

    def run(*args):
        return subprocess.check_output([*gpg, *args], input=password + '\n', text=True)

    try:
        run('--quick-generate-key', 'Rex fixture <fixture@example.invalid>', 'ed25519', 'cert', 'never')
        primary = next(line.split(':')[9] for line in run('--with-colons', '--list-keys').splitlines()
                       if line.startswith('fpr:'))
        run('--quick-add-key', primary, 'ed25519', 'sign', '3y')
        certificate.write_text(run('--armor', '--export', primary))
        secret = run('--armor', '--export-secret-subkeys', primary)
        yield primary, {'PACKAGE_SIGNING_KEY': secret, 'PACKAGE_SIGNING_PASSPHRASE': password}
    finally:
        subprocess.run(['gpgconf', '--homedir', str(home), '--kill', 'gpg-agent'])


def fixture_rpm(dist, version, arch):
    with tempfile.TemporaryDirectory() as tmp:
        spec = Path(tmp) / 'fixture.spec'
        spec.write_text(f"""Name: rex-rune
Version: {version}
Release: 1
Summary: Repository test
License: MIT
%description
Repository test
%install
mkdir -p %{{buildroot}}/usr/bin
printf '#!/bin/sh\\necho rex-rune %{{version}}\\n' > %{{buildroot}}/usr/bin/rex-rune
chmod 755 %{{buildroot}}/usr/bin/rex-rune
%files
/usr/bin/rex-rune
""")
        subprocess.run(['rpmbuild', '--quiet', '--define', f'_topdir {tmp}', '-bb',
                        '--target', arch, str(spec)], check=True)
        shutil.copyfile(next((Path(tmp) / 'RPMS').rglob('*.rpm')), dist / f'rex-rune-{version}-1.{arch}.rpm')
