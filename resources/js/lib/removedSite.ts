import { formatList } from '@/lib/format';
import type { AuditEntry } from '@/types/models';

/** What the Diary says about a site that is gone, and about its database. */
export function removedSite(target: string, meta: AuditEntry['meta']): string {
    const removed = `removed the site ${target}`;
    if (meta?.panel_only) return `${removed} from the panel only.`;
    if (meta?.number_taken) {
        const left = meta.database === 'left' ? ' Its database on another server was not deleted.' : '';
        return `${removed} from the panel. It was not on its server, so nothing was removed there.${left}`;
    }
    switch (meta?.database) {
        case 'left':
            return `${removed}. Its database stays on a server that did not answer.`;
        case 'dropped':
            return meta.names
                ? `${removed} and deleted its databases ${formatList(meta.names)}.`
                : `${removed} and deleted its database and role.`;
        case 'gone': {
            const gone = `${removed}. Its database was already gone from the server.`;
            if (!meta.names?.length) return gone;
            const copies =
                meta.names.length === 1 ? `copy ${meta.names[0]} is` : `copies ${formatList(meta.names)} are`;
            return `${gone} The restore ${copies} listed under Kept without a site.`;
        }
        case 'kept':
            return `${removed} and kept its database with access revoked.`;
        default:
            return `${removed}.`;
    }
}
