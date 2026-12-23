import { Link } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { ArrowRight, ChevronsUpDown } from '@/components/icons';
import { ProviderMark } from '@/components/icons/Chips';
import { cn } from '@/lib/cn';
import { formatPercent, shortened } from '@/lib/format';
import { isStale } from '@/lib/serverState';
import { toneText, type IconName, type StatusLook } from '@/lib/status';
import type { ServerProvider, ServerReading } from '@/types/models';

import { CrumbSwitcher, type Switcher } from './CrumbSwitcher';
import { Icon } from './Icon';
import { MeterBar } from './Meters';
import { PlaceMark } from './PlaceMark';

/** A name with more characters than this would be a column of syllables beside the mark. */
const BESIDE = 28;

interface PlaceCardProps {
    name: string;
    look: StatusLook;
    mark: ReactNode;
    switcher?: Switcher;
    foot?: ReactNode;
}

/** The place a menu belongs to: what it looks like, how it is, and the way to another one. */
export function PlaceCard({ name, look, mark, switcher, foot }: PlaceCardProps) {
    const long = name.length > BESIDE;
    const title = (
        <b
            title={name}
            className={cn(
                'line-clamp-3 text-[13.5px] leading-[1.35] font-semibold text-fg [overflow-wrap:anywhere]',
                long && 'col-span-full',
            )}
        >
            {name}
        </b>
    );
    const about = (
        <>
            <PlaceMark tone={look.tone}>{mark}</PlaceMark>
            <span className="flex min-w-0 flex-col gap-0.5">
                {!long && title}
                <span className={cn('text-[11.5px] leading-4', toneText[look.tone])}>{look.label}</span>
            </span>
            {switcher ? <ChevronsUpDown size={14} aria-hidden="true" className="text-fg-subtle" /> : <span />}
            {long && title}
        </>
    );
    const box = 'grid w-full grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-x-3 gap-y-2.5 p-2.5 text-left';
    return (
        <div className="rounded-lg border border-line bg-panel">
            {switcher ? (
                <CrumbSwitcher
                    {...switcher}
                    className={cn(
                        box,
                        'focus-inset transition-colors duration-[120ms] hover:bg-hover aria-expanded:bg-hover',
                        foot ? 'rounded-t-[7px]' : 'rounded-[7px]',
                    )}
                >
                    {about}
                </CrumbSwitcher>
            ) : (
                <div className={box}>{about}</div>
            )}
            {foot}
        </div>
    );
}

/** Below a site: the line down to the server it is on. */
export function OnServer({ id, name, provider }: { id: string; name: string; provider: ServerProvider }) {
    return (
        <Link
            href={`/servers/${id}`}
            prefetch
            aria-label={`On ${name}. Open the server`}
            title={name}
            className="focus-inset group relative grid h-9 grid-cols-[36px_minmax(0,1fr)_auto] items-center gap-x-3 rounded-b-[7px] border-t border-line-muted px-2.5 text-[12px] text-fg-2 transition-colors duration-[120ms] before:absolute before:-top-2.5 before:left-[28px] before:h-5 before:w-px before:bg-line-strong hover:bg-hover hover:text-fg"
        >
            <span className="relative z-1 grid size-5 place-items-center justify-self-center rounded-full bg-panel transition-colors duration-[120ms] group-hover:bg-hover">
                <ProviderMark provider={provider} size={14} />
            </span>
            <span className="trim-text truncate py-1">{shortened(name, 15)}</span>
            <ArrowRight
                size={12}
                aria-hidden="true"
                className="text-fg-subtle transition-transform duration-[120ms] group-hover:translate-x-0.5 motion-reduce:transition-none"
            />
        </Link>
    );
}

const parts: Array<[string, IconName, 'cpu_percent' | 'mem_used_percent' | 'disk_used_percent']> = [
    ['CPU', 'cpu', 'cpu_percent'],
    ['Memory', 'memory', 'mem_used_percent'],
    ['Disk', 'disk', 'disk_used_percent'],
];

/** Below a server: how full it is. The numbers are on its Overview, and here for who points at a bar. */
export function HowFull({ reading }: { reading?: ServerReading | null }) {
    // An old reading says nothing about now.
    const now = reading && !isStale(reading.at) ? reading : null;
    return (
        <div className="grid h-9 grid-cols-3 items-center gap-x-3 border-t border-line-muted px-2.5">
            {parts.map(([label, icon, key]) => {
                const percent = now?.[key];
                return (
                    <span
                        key={key}
                        title={
                            typeof percent === 'number' ? `${label} ${formatPercent(percent)}` : `${label} not measured`
                        }
                        className="flex h-full items-center gap-1.5 text-fg-subtle"
                    >
                        <Icon name={icon} size={12} />
                        <MeterBar label={label} percent={percent} className="min-w-0 flex-1" />
                    </span>
                );
            })}
        </div>
    );
}
