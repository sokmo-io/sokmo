import { useState } from 'react';

import { RuntimeMark, runtimeName } from '@/components/icons/Chips';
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

/** The site's icon in a tile. Its runtime sits on the corner, unless the runtime's mark is the icon. */
export function SiteTile({ site }: { site: { runtime: Runtime; favicon_url?: string } }) {
    const name = runtimeName(site.runtime);
    return (
        <span
            title={name}
            className="relative flex size-8 shrink-0 items-center justify-center rounded-lg border border-line bg-sunken"
        >
            <SiteMark site={site} size={18} />
            {site.favicon_url && (
                <span className="absolute -right-1 -bottom-1 flex size-4 items-center justify-center rounded-full border border-line bg-panel">
                    <RuntimeMark runtime={site.runtime} size={10} />
                </span>
            )}
            <span className="sr-only">{name}</span>
        </span>
    );
}
