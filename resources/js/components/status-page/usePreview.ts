import { useEffect, useState } from 'react';

import { panelJson } from '@/lib/panelHttp';
import { COLOUR, isWebAddress } from '@/lib/statusPages';
import type { StatusPageImage, StatusPageLook, StatusSiteChoice, StatusSiteOption } from '@/types/models';

interface Draft {
    name: string;
    sites: StatusSiteChoice[];
    look: StatusPageLook;
    images: StatusPageImage[];
}

/** The real page from the server, for what the form holds now. */
export function usePreview({ name, sites, look, images }: Draft, options: StatusSiteOption[]) {
    const [shown, setShown] = useState<{ html: string; colour_note: string | null } | null>(null);
    const [failed, setFailed] = useState(false);
    // What is half typed is left out until it is whole.
    const draft = JSON.stringify({
        name,
        sites: sites.map((site) => ({
            ...site,
            name: site.name.trim() || options.find((option) => option.id === site.id)?.name || 'Site',
        })),
        look: {
            ...look,
            accent: look.accent && COLOUR.test(look.accent) ? look.accent : null,
            links: look.links.filter((link) => link.label.trim() && isWebAddress(link.url)),
        },
        images: images.map((image) => ({ ...image, src: undefined })),
    });

    useEffect(() => {
        let current = true;
        const timer = window.setTimeout(() => {
            panelJson<{ html: string; colour_note: string | null }>({
                method: 'post',
                url: '/status-pages/preview',
                data: JSON.parse(draft) as Record<string, unknown>,
            })
                .then((answer) => {
                    if (!current) return;
                    setFailed(false);
                    setShown(answer);
                })
                .catch(() => current && setFailed(true));
        }, 350);
        return () => {
            current = false;
            window.clearTimeout(timer);
        };
    }, [draft]);

    return { html: shown?.html ?? null, colourNote: shown?.colour_note ?? null, failed };
}
