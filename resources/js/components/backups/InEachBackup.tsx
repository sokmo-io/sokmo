import type { ReactNode } from 'react';

import { Card, CardHeader } from '@/components/Card';
import { Icon, type IconSource } from '@/components/Icon';
import { Check, GitHub, Minus, X } from '@/components/icons';
import { cn } from '@/lib/cn';
import type { SiteBackups } from '@/types/pages';

import { IconTile } from '@/components/Tile';

function Part({
    icon,
    title,
    held,
    broken = false,
    where,
    about,
}: {
    icon: IconSource;
    title: string;
    /** Undefined for a thing that no backup has to hold. */
    held?: boolean;
    broken?: boolean;
    where: ReactNode;
    about?: string;
}) {
    return (
        <li
            title={about}
            className="flex min-w-0 items-center gap-3 border-line min-[360px]:max-md:even:border-l min-[360px]:max-md:even:pl-3 md:px-4 md:first:pl-0 md:last:pr-0 md:not-first:border-l"
        >
            <IconTile icon={icon} tone={broken ? 'bad' : held ? 'ok' : 'plain'} />
            <span className="flex min-w-0 flex-col gap-0.5">
                <span className="text-[13px] leading-5 font-medium text-fg max-sm:text-[12.5px]">{title}</span>
                <span
                    className={cn(
                        'flex items-center gap-1 text-[12px] leading-4',
                        broken ? 'text-danger-fg' : held ? 'text-success-fg' : 'text-fg-muted',
                    )}
                >
                    {held !== undefined && (
                        <Icon name={broken ? X : held ? Check : Minus} size={12} aria-hidden="true" />
                    )}
                    {where}
                </span>
            </span>
        </li>
    );
}

/** What a backup holds, and just as clearly what it does not. */
export function InEachBackup({ backups }: { backups: SiteBackups }) {
    // Another one that did not open says nothing about the newest.
    const broken = backups.last_good !== null && backups.tests.failed?.of_last_good === true;
    return (
        <Card as="section" aria-labelledby="in-each-backup-title">
            <CardHeader id="in-each-backup-title" title="What is in each backup" icon="release" />
            <ul className="grid px-4 pb-4 grid-cols-2 gap-x-3 gap-y-4 max-[359px]:grid-cols-1 max-[359px]:gap-y-3 md:grid-cols-4 md:gap-x-0">
                <Part
                    icon="database"
                    title="Database"
                    held
                    broken={broken}
                    where={broken ? 'Does not open' : 'Included'}
                />
                <Part icon="folder" title="Uploaded files" held={false} where="Not included" />
                <Part icon="env" title=".env" held={false} where="Not included" />
                <Part icon={GitHub} title="Code" where="On GitHub" about={backups.code} />
            </ul>
        </Card>
    );
}
