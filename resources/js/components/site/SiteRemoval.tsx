import { RemoveSite } from '@/components/RemoveSite';
import type { SiteShowPageProps } from '@/types/pages';

type Props = Pick<
    SiteShowPageProps,
    'site' | 'database_choice' | 'database_host' | 'database_copy' | 'database_copies' | 'ssh_access' | 'instead_sites'
>;

/** Sokmo needs its own login on the server for it, or a server that is gone. */
export const canRemove = ({ site, ssh_access }: Pick<Props, 'site' | 'ssh_access'>) =>
    Boolean(ssh_access?.agent || site.server_unreachable);

export function SiteRemoval({
    site,
    database_choice,
    database_host,
    database_copy,
    database_copies,
    ssh_access,
    instead_sites,
}: Props) {
    return (
        <RemoveSite
            site={site}
            database={database_choice}
            databaseHost={database_host}
            databaseCopy={database_copy}
            otherCopies={database_copies}
            access={ssh_access}
            insteadSites={instead_sites}
        />
    );
}
