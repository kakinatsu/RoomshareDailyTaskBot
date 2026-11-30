import {spawnSync} from 'node:child_process';
import {fileURLToPath} from 'node:url';
const cwd = fileURLToPath(new URL('.', import.meta.url));
for (const [command, args] of [
  ['cargo', ['+1.91.0', 'build', '--locked', '--release', '--target', 'wasm32-unknown-unknown']],
  ['wasm-bindgen', ['--target', 'web', '--out-dir', 'build', '--out-name', 'worker',
    '../../target/wasm32-unknown-unknown/release/roomshare_worker.wasm']],
]) {
  const result = spawnSync(command, args, {cwd, stdio: 'inherit'});
  if (result.error) throw result.error;
  if (result.status !== 0) process.exit(result.status ?? 1);
}
