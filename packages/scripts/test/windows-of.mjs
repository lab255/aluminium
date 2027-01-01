// The windows that the system shows for a process, asked from outside of it.
import { execFile } from 'node:child_process';

const read = (command, args) =>
  new Promise((done, fail) => {
    execFile(command, args, { encoding: 'utf8', timeout: 30_000, windowsHide: true }, (error, stdout, stderr) => (error ? fail(new Error(`${command}: ${error.message}\n${stderr}`)) : done(stdout)));
  });

// The window server's list. It gives no title to a program that may not
// record the screen; GitHub's runners may.
const MACOS = `
ObjC.import('CoreGraphics');
function run([pid]) {
  const ONSCREEN = 1, NO_DESKTOP = 16;
  const all = ObjC.deepUnwrap(ObjC.castRefToObject($.CGWindowListCopyWindowInfo(ONSCREEN | NO_DESKTOP, 0)));
  return JSON.stringify(all.filter((w) => w.kCGWindowOwnerPID == pid).map((w) => w.kCGWindowName || '(no title)'));
}`;

/** The titles of the windows on screen that belong to the process `pid`. */
export async function windowsOf(pid) {
  if (process.platform === 'darwin') return JSON.parse(await read('osascript', ['-l', 'JavaScript', '-e', MACOS, String(pid)]));
  if (process.platform === 'win32') {
    // The last column is the title of the process's window. (PowerShell can say
    // it too, but takes ten seconds and more to start on an arm64 runner.)
    const row = (await read('tasklist.exe', ['/v', '/fo', 'csv', '/nh', '/fi', `PID eq ${pid}`])).trim();
    const title = row.startsWith('"') ? row.slice(1, -1).split('","').at(-1) : 'N/A';
    return title === 'N/A' ? [] : [title];
  }
  // X11: every window with a name, then whose it is and whether it is mapped.
  const named = [...(await read('xwininfo', ['-root', '-tree'])).matchAll(/^\s+(0x[0-9a-f]+) "(.*)": \(/gm)];
  const mine = await Promise.all(named.map(async ([, id, title]) => {
    try {
      const [owner, about] = await Promise.all([read('xprop', ['-id', id, '_NET_WM_PID']), read('xwininfo', ['-id', id])]);
      return owner.trim().endsWith(`= ${pid}`) && about.includes('IsViewable') ? title : null;
    } catch {
      return null; // It has closed since.
    }
  }));
  return mine.filter((title) => title !== null);
}

/** Whether the process `pid` has the library `name` loaded, on Windows. */
export async function hasLoaded(pid, name) {
  return (await read('tasklist.exe', ['/m', name, '/fo', 'csv', '/nh', '/fi', `PID eq ${pid}`])).trim().startsWith('"');
}
