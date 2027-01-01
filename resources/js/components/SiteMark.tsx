import { useState } from 'react';

import { RuntimeMark } from '@/components/icons/Chips';
import { tile } from '@/components/Tile';
import { cn } from '@/lib/cn';
import { kindName } from '@/lib/kinds';
import type { Runtime } from '@/types/models';

/** A site's own favicon, or its runtime's mark when it has none. The name beside it says which site it is. */
export function SiteMark({ site, size = 16 }: { site: { runtime: Runtime; favicon_url?: string }; size?: number }) {
    const [broken, setBroken] = useState<string>();
    if (!site.favicon_url || broken === site.favicon_url) {
        return <RuntimeMark runtime={site.runtime} size={size} />;
    }
    return (
        <img
            src={site.favicon_url}
            alt=""
            width={size}
            height={size}
            decoding="async"
            onError={() => setBroken(site.favicon_url)}
            className="shrink-0 rounded-[3px] object-contain"
            style={{ width: size, height: size }}
        />
    );
}

/** The site's icon in a tile. */
export function SiteTile({ site }: { site: { runtime: Runtime; favicon_url?: string } }) {
    return (
        <span className={cn(tile.sm, 'border border-line bg-sunken')}>
            <SiteMark site={site} size={16} />
        </span>
    );
}

/** The marks of Go and PHP are wide, so at the size of the Rust one nobody could read them. */
const markSizes: Record<Runtime, number> = { rust: 14, go: 24, php: 19, unknown: 16 };

/** The mark of the site's language beside its name, unless its icon is that mark already. */
export function SiteKind({ site }: { site: { runtime: Runtime; favicon_url?: string } }) {
    const name = kindName[site.runtime];
    return (
        <span title={name} className="inline-flex shrink-0 items-center">
            {site.favicon_url && (
                <span className="-my-1 inline-flex">
                    <RuntimeMark runtime={site.runtime} size={markSizes[site.runtime]} />
                </span>
            )}
            <span className="sr-only">{name}</span>
        </span>
    );
}
