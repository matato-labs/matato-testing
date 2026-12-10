"""Host-side transport for `execute --local`. Never execute project code here."""
import io
import json
import os
from pathlib import Path
import re
import signal
import subprocess as sp
import sys
import tarfile
import tempfile


PROJECT = Path.cwd()
CATALOG = Path('.matato-testing')
WORK = '/tmp/matato-testing-active'
ORIGIN = 'http://127.0.0.1:18765'
MIB = 1024 * 1024


def guest(*argv, **kwargs):
    kwargs.setdefault('stdin', sp.DEVNULL)
    return sp.run(['docker', 'exec', '-i', '-w', WORK, CID, *argv], **kwargs)


def input_paths():
    paths = [CATALOG / 'local.sh']
    paths.extend(p for p in (CATALOG / 'suites', CATALOG / 'scenarios') if p.exists())
    manifest = CATALOG / 'local.files'
    if manifest.exists():
        if manifest.resolve() != PROJECT / manifest:
            raise ValueError('local.files must not be a symlink')
        paths.extend(Path(s) for s in manifest.read_text().splitlines() if s)
    for path in paths:
        if (path == Path('.') or path.is_absolute() or '..' in path.parts
                or path.resolve() != PROJECT / path or not path.exists()):
            raise ValueError(f'expected a project-relative input: {path}')
        yield path


def input_filter(member):
    parts = Path(member.name).parts
    if ('.git' in parts or any(p == '.env' or p.startswith('.env.') for p in parts)
            or parts[:2] == ('.matato-testing', 'results')):
        raise ValueError(f'cannot stage private or stale input: {member.name}')
    if not (member.isfile() or member.isdir()):
        raise ValueError(f'expected a regular file or directory: {member.name}')
    return member


def upload():
    with tempfile.TemporaryFile() as bundle:
        with tarfile.open(fileobj=bundle, mode='w') as archive:
            for path in input_paths():
                archive.add(path, filter=input_filter)
        bundle.seek(0)
        guest('tar', '--no-same-owner', '-xf', '-', stdin=bundle, check=True, timeout=120)


def stage_report(stage, archive, member):
    if member.isdir():
        return
    name = member.name.removeprefix('./')
    if not re.fullmatch(r'latest\.json|runs/[0-9a-f]{32}/(?:report\.md|screenshot-[0-9]{6}\.png)', name):
        raise ValueError('unexpected result file')
    if not member.isfile() or member.issparse() or member.size > (2 if name.endswith('.png') else 8) * MIB:
        raise ValueError('invalid result file')
    dest = stage / name
    dest.parent.mkdir(parents=True, exist_ok=True)
    with dest.open('xb') as f:
        f.write(archive.extractfile(member).read())


def copy_reports():
    # Never extract guest-controlled archive paths, links or device nodes on the host.
    limit = 24 * MIB
    packed = guest('bash', '-o', 'pipefail', '-c',
                   f'tar -C .matato-testing/results -cf - . | head -c {limit + 1}',
                   stdout=sp.PIPE, check=True, timeout=30).stdout
    if len(packed) > limit:
        raise ValueError('result bundle exceeds 24 MiB')
    results = PROJECT / CATALOG / 'results'
    if results.resolve() != results or (results / 'runs').is_symlink():
        raise ValueError('unsafe results directory')
    results.mkdir(mode=0o700, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=results) as tmp:
        stage = Path(tmp)
        with tarfile.open(fileobj=io.BytesIO(packed), mode='r:') as archive:
            for member in archive:
                stage_report(stage, archive, member)
        latest = stage / 'latest.json'
        snapshot = json.loads(latest.read_bytes())
        verdict = snapshot['status']
        if verdict not in ('pass', 'fail', 'blocked'):
            raise ValueError('invalid report status')
        for run in stage.glob('runs/*'):
            target = results / 'runs' / run.name
            target.parent.mkdir(mode=0o700, exist_ok=True)
            if target.exists() or target.is_symlink():
                raise ValueError('screenshot run already exists')
            run.rename(target)
            print(f'Local screenshot report: {target / "report.md"}')
        latest.replace(results / 'latest.json')
        print(f'Local report: {results / "latest.json"}')
        if snapshot.get('runner_error') is not None:
            return 3
        return {'pass': 0, 'fail': 1, 'blocked': 2}[verdict]


class CleanupFailed(RuntimeError):
    pass


def cancel_phase(pidfile, child):
    try:
        guest('bash', '-c', 'read -r pid < "$1" && kill -TERM -- "-$pid"', '--', pidfile, timeout=5)
        return child.wait(timeout=10)
    except sp.TimeoutExpired as e:
        child.kill()
        raise CleanupFailed('could not confirm guest cancellation; recreate the DevPod') from e


def phase(name, seconds, *args):
    # docker exec does not forward signals. Address only this phase's timeout group.
    pidfile = f'.matato-testing/.pid-{name}'
    launch = 'echo $$ > "$1"; shift; exec timeout -k 5 "$@"'
    command = ['docker', 'exec', '-w', WORK, CID, 'bash', '-c', launch, '--', pidfile, str(seconds), *args]
    with sp.Popen(command, start_new_session=True, stdin=sp.DEVNULL) as child:
        try:
            return child.wait(timeout=seconds + 15)
        except KeyboardInterrupt:
            status = cancel_phase(pidfile, child)
            if name == 'run':
                # A signal can arrive after the guest commits its report but before it exits.
                return None if status < 0 or status >= 128 else status
            raise
        except sp.TimeoutExpired:
            cancel_phase(pidfile, child)
            raise


def replay():
    upload()
    deploy = ['bash', '.matato-testing/local.sh']
    try:
        if phase('start', 120, *deploy, 'start') != 0:
            raise ValueError('local.sh start failed')
        cmd = ['env']
        if os.getenv('MATATO_BROWSER_SCREENSHOTS') == '1':
            cmd.append('MATATO_BROWSER_SCREENSHOTS=1')
        status = phase('run', 600, *cmd, 'matato-testing', 'execute', *SELECTION, '--origin', ORIGIN)
        if status is None:
            return copy_reports()
        if status not in (0, 1, 2, 3):
            raise ValueError(f'guest runner failed: exit {status}')
        copy_reports()
        return status
    finally:
        try:
            stopped = phase('stop', 120, *deploy, 'stop') == 0
        except (KeyboardInterrupt, OSError, sp.SubprocessError) as e:
            raise CleanupFailed('app cleanup interrupted; recreate the selected DevPod') from e
        if not stopped:
            raise CleanupFailed('app cleanup failed; inspect or recreate the selected DevPod')


def main():
    meta = json.loads(sp.check_output(['docker', 'container', 'inspect', CID], timeout=15))[0]
    if not meta['State']['Running'] or meta['HostConfig']['NetworkMode'] != 'none':
        raise ValueError('--local needs a running, network-isolated container (--network=none)')
    if meta['HostConfig']['Privileged'] or any(m['Type'] == 'bind' for m in meta['Mounts']):
        raise ValueError('--local refuses privileged containers and host bind mounts; use the vm/ template')
    if not (CATALOG / 'local.sh').is_file():
        raise ValueError('missing .matato-testing/local.sh; plan and review local deployment first')
    # Exclusive even across host processes. Never clean another run's files.
    if sp.run(['docker', 'exec', CID, 'mkdir', '-m', '700', WORK]).returncode:
        raise ValueError('cannot reserve guest directory; check for an active or interrupted run')
    release = True
    try:
        return replay()
    except CleanupFailed:
        release = False
        raise
    finally:
        if release:
            guest('rm', '-rf', WORK, check=True, timeout=30)


def cancel(*_):
    raise KeyboardInterrupt


if __name__ == '__main__':
    CID, *SELECTION = sys.argv[1:]
    os.umask(0o077)
    signal.signal(signal.SIGTERM, cancel)
    try:
        sys.exit(main())
    except (OSError, ValueError, KeyError, RuntimeError, sp.SubprocessError, tarfile.TarError, KeyboardInterrupt) as error:
        print(f'Local replay did not complete: {str(error) or "cancelled"}', file=sys.stderr)
        sys.exit(3)
