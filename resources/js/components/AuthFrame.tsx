import type { ReactNode } from 'react';

import { HealthFieldArt } from '@/components/illustrations';
import { Logo } from '@/components/Logo';
import { cn } from '@/lib/cn';

/**
 * The frame for the pages outside the panel (sign in, two-factor, errors),
 * in direction E: the logo on the top line, the work in one bordered panel
 * in a calm left column, and on wide screens a sunken pane on the right
 * past a hairline, holding the site-health field (most cells healthy, one
 * deploying, one slow) and one sentence of what Sokmo does. On phones the
 * pane is left out, so the form comes first.
 *
 * `panel={false}` drops the box around the content (the error page).
 */
export function AuthFrame({
    children,
    aside = true,
    panel = true,
}: {
    children: ReactNode;
    aside?: boolean;
    panel?: boolean;
}) {
    return (
        <div
            className={cn(
                'grid min-h-dvh grid-cols-1 bg-canvas text-fg',
                aside && 'lg:grid-cols-[minmax(0,1fr)_minmax(0,1fr)]',
            )}
        >
            <div className="flex min-w-0 flex-col px-4 py-6 sm:px-10 lg:px-14">
                <a href="/" className="self-start rounded-md" aria-label="Sokmo">
                    <Logo size={22} />
                </a>
                <main
                    className={cn(
                        'flex w-full flex-1 flex-col justify-start pt-12 pb-10 sm:pt-16 lg:justify-center lg:py-16',
                        aside ? 'mx-auto max-w-[400px]' : 'max-w-[460px] sm:ml-[max(0px,calc((100%-920px)/2))]',
                    )}
                >
                    {panel ? <div className="plane flex flex-col p-5 sm:p-6">{children}</div> : children}
                </main>
            </div>
            {aside && (
                <aside
                    aria-label="About Sokmo"
                    className="relative hidden flex-col justify-center gap-9 overflow-hidden border-l border-line bg-sunken px-14 py-14 lg:flex xl:px-20"
                >
                    <figure className="flex w-full max-w-[30rem] flex-col gap-4">
                        <figcaption className="flex items-center justify-between">
                            <span className="lbl">Site health</span>
                            <span className="ui-live">
                                <i aria-hidden="true" />
                                LIVE
                            </span>
                        </figcaption>
                        <HealthFieldArt />
                        <ul aria-hidden="true" className="flex flex-wrap gap-x-4 gap-y-1.5 text-[12px] text-fg-muted">
                            <li className="inline-flex items-center gap-1.5">
                                <i className="size-[9px] rounded-[2px] bg-cell-ok" />
                                Healthy
                            </li>
                            <li className="inline-flex items-center gap-1.5">
                                <i className="ui-stripes size-[9px] rounded-[2px]" />
                                Deploying
                            </li>
                            <li className="inline-flex items-center gap-1.5">
                                <i className="size-[9px] rounded-[2px] bg-cell-warn" />
                                Slow
                            </li>
                        </ul>
                    </figure>
                    <div className="flex max-w-[30rem] flex-col gap-3">
                        <p className="text-hero leading-[1.15] text-balance text-fg">
                            Your Laravel apps, on your own servers.
                        </p>
                        <p className="max-w-[46ch] text-[13px] leading-relaxed text-pretty text-fg-muted">
                            Sokmo deploys each release, checks its health, and puts the last good release back when a
                            check fails.
                        </p>
                    </div>
                </aside>
            )}
        </div>
    );
}
