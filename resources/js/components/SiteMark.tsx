import { useState } from 'react';

import { RuntimeMark } from '@/components/icons/Chips';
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
