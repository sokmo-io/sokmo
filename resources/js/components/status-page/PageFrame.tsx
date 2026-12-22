import { useCallback, useEffect, useRef, useState } from 'react';

import { cn } from '@/lib/cn';
import type { StatusPageImage, StatusPageLayout } from '@/types/models';

/** Brings the shown page up to date without loading it again, so it keeps its place and does not flash. */
function paint(shown: Document, { html, images, layout, still }: Omit<PageFrameProps, 'title' | 'width'>) {
    const next = new DOMParser().parseFromString(html, 'text/html');
    const status = next.getElementById('status');
    if (!status) return;
    // The layouts differ in how they show the sites, so a small picture shows nothing else.
    if (still) for (const part of status.querySelectorAll('.masthead, section:not(:has(#uptime))')) part.remove();
    for (const image of status.querySelectorAll<HTMLElement>('[data-image]')) {
        const src = images.find((one) => one.kind === image.dataset.image)?.src;
        if (src) image.setAttribute(image.tagName === 'SOURCE' ? 'srcset' : 'src', src);
    }
    shown.getElementById('status')?.replaceWith(shown.importNode(status, true));

    const theme = next.documentElement.dataset.theme;
    if (theme) shown.documentElement.dataset.theme = theme;
    else delete shown.documentElement.dataset.theme;
    shown.body.className = layout ? next.body.className.replace(/layout-\w+/, `layout-${layout}`) : next.body.className;

    shown.head.querySelector('style')?.remove();
    const brand = next.head.querySelector('style');
    if (brand) shown.head.append(shown.importNode(brand, true));
}

interface PageFrameProps {
    title: string;
    html: string;
    images: StatusPageImage[];
    /** Shows the page in another layout than its own. */
    layout?: StatusPageLayout;
    /** The width of the screen it is shown for. It is made smaller to fit. */
    width: number;
    /** A picture to look at, not a page to use. */
    still?: boolean;
    className?: string;
}

/** The real public page in a frame. No scripts run in it. Same origin, so the page's own font loads. */
export function PageFrame({ title, html, images, layout, width, still = false, className }: PageFrameProps) {
    const box = useRef<HTMLDivElement>(null);
    const frame = useRef<HTMLIFrameElement>(null);
    const [first] = useState(html);
    const [room, setRoom] = useState(0);
    const [height, setHeight] = useState(still ? 700 : 400);
    const scale = room ? Math.min(1, room / width) : 1;

    const update = useCallback(() => {
        const shown = frame.current?.contentDocument;
        if (!shown?.getElementById('status')) return;
        paint(shown, { html, images, layout, still });
        if (!still && shown.body.scrollHeight) setHeight(shown.body.scrollHeight);
    }, [html, images, layout, still]);

    // The width changes how the lines break, so the height is measured again.
    useEffect(update, [update, width]);

    useEffect(() => {
        const element = box.current;
        if (!element) return;
        const observer = new ResizeObserver(() => setRoom(element.clientWidth));
        observer.observe(element);
        return () => observer.disconnect();
    }, []);

    return (
        <div
            ref={box}
            className={cn('bg-canvas', still ? 'overflow-hidden' : 'overflow-x-hidden overflow-y-auto', className)}
        >
            <div className="mx-auto overflow-hidden" style={{ width: width * scale, height: height * scale }}>
                <iframe
                    ref={frame}
                    title={title}
                    sandbox="allow-same-origin"
                    srcDoc={first}
                    onLoad={update}
                    tabIndex={still ? -1 : undefined}
                    aria-hidden={still || undefined}
                    style={{ width, height, transform: `scale(${scale})` }}
                    className={cn('block max-w-none origin-top-left', still && 'pointer-events-none')}
                />
            </div>
        </div>
    );
}
