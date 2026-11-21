const { spawnSync } = require('node:child_process');

const args = process.argv.slice(2);
// Without a devUrl, Tauri CLI otherwise serves frontendDist over HTTP.
if (args[0] === 'dev' && !args.includes('--no-dev-server')) args.splice(1, 0, '--no-dev-server');

const result = spawnSync(process.execPath, [require.resolve('@tauri-apps/cli/tauri.js'), ...args], {
  stdio: 'inherit',
});
if (result.error) throw result.error;
process.exitCode = result.status ?? 1;
