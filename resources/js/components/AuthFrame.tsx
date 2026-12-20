import type { ReactNode } from 'react';

import { HealthFieldArt } from '@/components/illustrations';
import { Logo } from '@/components/Logo';
import { cn } from '@/lib/cn';

/** Standalone account and error pages. The example fleet is hidden on phones. */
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
            <div className="flex min-w-0 flex-col px-4 py-6 max-lg:pt-[calc(1.5rem+env(safe-area-inset-top))] max-lg:pb-[calc(1.5rem+env(safe-area-inset-bottom))] sm:px-10 lg:px-14">
                <a href="/" className="self-start rounded-md" aria-label="Sokmo">
                    <Logo size={22} />
                </a>
                <main
                    className={cn(
                        'flex w-full flex-1 flex-col justify-center pt-6 pb-16 lg:pt-16 lg:pb-10 lg:py-16',
                        aside ? 'mx-auto max-w-[400px]' : 'mx-auto max-w-3xl',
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
                            <span className="text-xs text-fg-muted">Example fleet</span>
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
                </aside>
            )}
        </div>
    );
}
