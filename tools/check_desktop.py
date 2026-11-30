"""Actual binary smoke tests; no display, audio device, or HTTP server required."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def run(*args, ok=True, env=None):
    result = subprocess.run(args, cwd=ROOT, text=True, capture_output=True, env=env)
    output = result.stdout + result.stderr
    if (result.returncode == 0) != ok:
        raise AssertionError(f'{args}: exit {result.returncode}\n{output}')
    return output


def desktop(*args, **kwargs):
    return run('cargo', 'run', '--locked', '--quiet', '-p', 'mcore-desktop', '--', *args, **kwargs)


def main():
    tree = run('cargo', 'tree', '--locked', '-p', 'mcore-cli', '--edges', 'normal')
    assert not re.search(r'\b(?:eframe|egui|egui_dock|rfd|mcore-desktop) v', tree), tree
    assert '--check-session' in desktop('--help')
    with tempfile.TemporaryDirectory() as tmp:
        project = Path(tmp) / 'module-project'
        shutil.copytree(ROOT / 'examples' / 'language-modules', project)
        assert 'session valid:' in desktop('--check-session', str(project))
        run('cargo', 'run', '--locked', '--quiet', '-p', 'mcore-cli', '--', 'check', str(project))
        module = project / 'modules' / 'motif.mcore'
        module.write_text(module.read_text(encoding='utf-8') + '\n@\n', encoding='utf-8')
        assert 'motif.mcore' in desktop('--check-session', str(project), ok=False)
    if os.name == 'posix' and os.uname().sysname == 'Linux':
        env = dict(os.environ)
        for key in ('DISPLAY', 'WAYLAND_DISPLAY'):
            env.pop(key, None)
        assert 'requires a Wayland or X11 display' in desktop(ok=False, env=env)
    print('Desktop headless integration: PASS')


if __name__ == '__main__':
    main()
