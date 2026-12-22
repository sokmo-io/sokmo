import { loadSearchIndex, useSearchIndex } from '@/lib/searchIndex';
import type { PublicId } from '@/types/models';
import type { SiteOption } from '@/types/pages';
import type { PaletteSite } from '@/types/shared';

import { Picker } from './Picker';
import { SearchStatus } from './SearchStatus';

interface SitePickerProps {
    site: SiteOption | null;
    /** Leaves out sites that this page does not show. */
    among: (site: PaletteSite) => boolean;
    onPick: (site: PublicId | null) => void;
    className?: string;
}

/** Picks one of many sites, or all of them. The names come when someone reaches for it. */
export function SitePicker({ site, among, onPick, className }: SitePickerProps) {
    const { index } = useSearchIndex();
    const sites = (index?.sites ?? []).filter(among).map(({ id, name, domain }) => ({
        value: id,
        label: name,
        hint: domain,
    }));
    return (
        <Picker
            label="Site"
            size="bar"
            value={site?.id ?? ''}
            text={site?.name ?? 'All sites'}
            options={[{ value: '', label: 'All sites' }, ...sites]}
            searchable
            searchPlaceholder="Find a site"
            status={index ? undefined : <SearchStatus rows={6} />}
            onNear={() => void loadSearchIndex()}
            onChange={(id) => onPick(id || null)}
            className={className}
        />
    );
}
