import type { Backup } from '@/types/models';

/** The agent's own words, which do not say why. They come from `JobProblem::UploadRefused`. */
export const uploadRefused = 'The storage service refused the upload. Test the storage connection.';

/** The start of what the storage client says when a key does not work, from `src/services/object_storage.rs`. */
export const keyRefused = [
    'The key may not write to ',
    'The key may not read from ',
    'The key may not list the uploads in ',
    'The key may not delete from ',
    'The storage service did not accept the keys.',
    "The storage service doesn't know this access key.",
    "The secret key doesn't match the access key.",
];

/**
 * Did the storage service refuse the copy? Then another try fails too until somebody repairs the connection.
 * `detail` is the reason when it is known. Any other error is null and keeps its own words.
 */
export function refusedCopy(error: string | null | undefined): { detail: string | null } | null {
    if (!error) return null;
    if (error === uploadRefused) return { detail: null };
    return keyRefused.some((start) => error.startsWith(start)) ? { detail: error } : null;
}

/** Where a copy stopped. The server cannot place a refusal that came before its job began. */
export const stoppedAt = (copy: Backup): Backup['stopped_at'] => (refusedCopy(copy.error) ? 'bucket' : copy.stopped_at);

/** What helps after a refusal, for who may do it and for who may not. */
export const refusedAdvice = (canManage: boolean) =>
    canManage
        ? 'Test its connection in Storage, then back up again.'
        : 'Ask an admin or owner of this team to test its connection in Storage.';
