// Writes a file to the browser's Origin Private File System, in a worker: the
// page can be too busy to take part in each step of it. Used through
// opfs_audio_write in app-glue.js.
//
// In: {id, path, bytes}: the names of the folders and the file, and a Uint8Array.
// Out: {id, file}, or {id, error} with an Error.

async function write(path, bytes) {
    let dir = await navigator.storage.getDirectory();
    for (const name of path.slice(0, -1)) dir = await dir.getDirectoryHandle(name, { create: true });
    const handle = await dir.getFileHandle(path.at(-1), { create: true });
    const access = await handle.createSyncAccessHandle();
    try {
        // The file can be there already, and be longer.
        access.truncate(0);
        for (let at = 0; at < bytes.length;) {
            const written = access.write(bytes.subarray(at), { at });
            if (!(written > 0)) throw new Error('nothing was written');
            at += written;
        }
        access.flush();
    } finally {
        access.close();
    }
    return handle.getFile();
}

onmessage = async ({ data: { id, path, bytes } }) => {
    try {
        postMessage({ id, file: await write(path, bytes) });
    } catch (error) {
        postMessage({ id, error });
    }
};
