/**
 * Sokmo refuses to connect when a server's SSH host key is not the one it pinned, and the job
 * fails with a message that starts "SECURITY: the SSH host key of …". Pages that show a job's
 * error use this to explain it and point at the server page, where the key can be re-trusted.
 */
export function isHostKeyMismatch(text: string | null | undefined): boolean {
    return typeof text === 'string' && /SECURITY: the SSH host key/i.test(text);
}

/** Only older setups need the message to identify the server whose key changed. */
export function hostKeyServer(
    code: string | undefined,
    text: string | null | undefined,
    server: { id?: string; name?: string },
    database?: { id: string; name: string } | null,
): { id?: string; name?: string } | undefined {
    if (code === 'database_host_key') return database ?? server;
    if (code === 'app_host_key') return server;
    if (code != null || !isHostKeyMismatch(text)) return undefined;
    return database && text?.startsWith(`Could not connect to ${database.name}. `) ? database : server;
}

/** The command that prints a server's host key fingerprint, to run on its console. */
export const FINGERPRINT_COMMAND = 'ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub';
