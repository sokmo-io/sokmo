import type { ReactNode } from 'react';

import { Card, CardHeader } from '@/components/Card';
import { Check, GitHub, Globe, Server } from '@/components/icons';
import { cn } from '@/lib/cn';
import { wayOfPush, type WayStop } from '@/lib/buildSettings';
import type { SiteBuild, SiteDetail } from '@/types/models';

/** One stop of a way that goes down. A line leads to the next one. */
export function Stop({
    mark,
    name,
    about,
    builds = false,
    tight = false,
}: {
    mark: ReactNode;
    name: string;
    about: string;
    builds?: boolean;
    /** In half of a dialog. */
    tight?: boolean;
}) {
    return (
        <li
            className={cn(
                'relative flex min-w-0 items-start gap-3 not-last:pb-[18px]',
                'not-last:after:absolute not-last:after:top-[34px] not-last:after:bottom-0 not-last:after:left-4 not-last:after:w-0.5 not-last:after:bg-line-strong',
                tight && 'max-sm:gap-2',
            )}
        >
            <span
                aria-hidden="true"
                className={cn(
                    'grid size-[34px] shrink-0 place-items-center rounded-lg border',
                    builds ? 'border-info-line bg-info-muted text-info-fg' : 'border-line-strong bg-raised text-fg-2',
                )}
            >
                {mark}
            </span>
            <span className="min-w-0">
                <span
                    title={name}
                    className={cn(
                        'line-clamp-2 text-[13px] leading-[18px] font-medium [overflow-wrap:anywhere] text-fg',
                        tight && 'max-sm:text-[12.5px]',
                    )}
                >
                    {name}
                </span>
                <span
                    className={cn(
                        'block text-[12px] leading-4 text-pretty',
                        tight && builds ? 'text-info-fg' : 'text-fg-muted',
                    )}
                >
                    {about}
                </span>
            </span>
        </li>
    );
}

const marks: Record<WayStop['is'], ReactNode> = {
    code: <GitHub size={16} />,
    server: <Server size={16} />,
    try: <Check size={16} />,
    site: <Globe size={16} />,
};

export function BuildWay({ site, build }: { site: SiteDetail; build: SiteBuild }) {
    return (
        <Card as="section" aria-labelledby="build-way-title" className="flex-1">
            <CardHeader
                id="build-way-title"
                title="After each push"
                icon="git-branch"
                beside
                description={build.tries_first && 'Zero downtime'}
            />
            <ol className="px-4 pt-1.5 pb-4">
                {wayOfPush(site, build).map(({ is, ...stop }) => (
                    <Stop key={is} mark={marks[is]} {...stop} />
                ))}
            </ol>
            {!build.tries_first && (
                <p className="border-t border-line px-4 py-3 text-[12.5px] leading-[18px] text-pretty text-fg-muted">
                    A newer sokmo-agent on {site.server_name ?? 'the server'} tries each release before visitors get it.
                </p>
            )}
        </Card>
    );
}
