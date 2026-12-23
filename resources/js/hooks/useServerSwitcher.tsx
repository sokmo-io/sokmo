import type { Switcher } from '@/components/CrumbSwitcher';
import { ProviderMark } from '@/components/icons/Chips';
import { PlaceMark } from '@/components/PlaceMark';
import { SearchStatus } from '@/components/SearchStatus';
import { loadSearchIndex, useSearchIndex } from '@/lib/searchIndex';
import { hasTab, tabHref } from '@/lib/serverParts';
import { listedLook } from '@/lib/serverState';
import { searchRows } from '@/lib/siteSearch';
import type { PublicId } from '@/types/models';
import type { ServerTab } from '@/types/pages';

import { useFleetCounts } from './useFleetCounts';

/** With this few servers, all of them are in view and headings would only be in the way. */
const FEW = 10;

/** The menu after a server's name that goes to another server: those of the same project first. */
export function useServerSwitcher(
    server: { id: PublicId; project_id?: PublicId },
    /** The open part. The other server opens on the same one, or on its overview when it does not have it. */
    tab: ServerTab | null = null,
): Switcher | undefined {
    const total = useFleetCounts().servers ?? 0;
    const { index } = useSearchIndex();
    if (total < 2) {
        return undefined;
    }

    function find(query: string) {
        const found = searchRows(index?.servers ?? [], query, (other) => [other.name, other.ip_address ?? '']);
        const near = found.filter((other) => other.project_id === server.project_id);
        const far = found.filter((other) => other.project_id !== server.project_id);
        const headed = !query.trim() && total > FEW && near.length > 0 && far.length > 0;
        // What was typed decides the order; without that, the project does.
        return (query.trim() ? found : [...near, ...far]).map((other, at) => ({
            label: other.name,
            hint: other.ip_address,
            href: tabHref(other.id, tab && hasTab(tab, other.lists) ? tab : 'overview'),
            icon: (
                <PlaceMark tone={listedLook(other).tone} small>
                    <ProviderMark provider={other.provider} size={16} />
                </PlaceMark>
            ),
            current: other.id === server.id,
            group: headed ? (at < near.length ? 'In this project' : 'Other projects') : undefined,
        }));
    }

    return {
        label: 'Switch to another server',
        placeholder: 'Find a server',
        find,
        status: index ? undefined : <SearchStatus rows={Math.min(total, 7)} places />,
        onNear: () => void loadSearchIndex(),
    };
}
