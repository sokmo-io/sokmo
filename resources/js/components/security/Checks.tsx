import { Card } from '@/components/Card';
import { Icon } from '@/components/Icon';
import { ChevronRight } from '@/components/icons';
import { cn } from '@/lib/cn';
import { securityGroups, standingWords } from '@/lib/security';
import type { SecurityCheck } from '@/types/security';

import { SeenText, Sources, Tick } from './bits';

/** The words under a check that is neither fine nor something to look at. */
const instead: Partial<Record<SecurityCheck['state'], string>> = {
    not_read: 'It could not be read. Sokmo tries again within the hour.',
    does_not_apply: 'There is nothing of this on the server.',
    accepted: 'Accepted on purpose',
};

function CheckRow({ check }: { check: SecurityCheck }) {
    return (
        <details className="group/check border-line-muted not-first:border-t">
            <summary className="focus-inset -mx-2 flex min-h-12 cursor-pointer list-none items-center gap-2.5 rounded-md px-2 py-1.5 hover:bg-hover [&::-webkit-details-marker]:hidden">
                <Tick state={check.state} small />
                <span className="sr-only">{standingWords[check.state]}: </span>
                <span className="grid min-w-0 flex-1 gap-px">
                    <span className="text-[13px] leading-[18px] font-medium text-pretty text-fg">{check.title}</span>
                    <span className="text-[12px] leading-4 text-fg-muted">
                        {instead[check.state] ?? (check.fact && <SeenText seen={check.fact} />)}
                    </span>
                </span>
                <ChevronRight
                    size={14}
                    aria-hidden="true"
                    className="ui-chevron shrink-0 text-fg-subtle group-open/check:rotate-90"
                />
            </summary>
            <div className="grid gap-1.5 pb-3 pl-[26px] text-[12.5px] leading-[18px] text-fg-2">
                <p className="text-pretty">{check.why}</p>
                <Sources sources={check.sources} />
            </div>
        </details>
    );
}

/** Everything that needs nobody, in one closed group. */
export function ChecksCard({
    checks,
    all,
    old,
    tiles,
}: {
    checks: SecurityCheck[];
    all: boolean;
    old: boolean;
    tiles: boolean;
}) {
    const groups = securityGroups
        .map((group) => ({ ...group, checks: checks.filter((check) => check.group === group.group) }))
        .filter((group) => group.checks.length > 0);
    const counts = groups
        .map((group) => ({ ...group, checks: group.checks.filter((check) => check.state !== 'does_not_apply') }))
        .filter((group) => group.checks.length > 0);
    const fine = checks.every((check) => check.state === 'fine' || check.state === 'does_not_apply');
    return (
        <Card as="section">
            <details className="group">
                <summary
                    className={cn(
                        'focus-inset flex cursor-pointer list-none flex-wrap items-center gap-x-3 rounded-lg px-3.5 hover:bg-hover sm:px-4 [&::-webkit-details-marker]:hidden',
                        tiles ? 'min-h-13 sm:gap-y-3 sm:pt-3.5 sm:group-open:pb-3.5' : 'min-h-13',
                    )}
                >
                    <Tick state={old || !fine ? 'not_read' : 'fine'} />
                    <h2 className="flex-1 text-[13px] leading-[18px] font-medium text-fg">
                        {all ? 'See each check' : fine ? 'See the fine ones' : 'See the others'}
                    </h2>
                    {!tiles && (
                        <ul className="flex gap-3 text-[12.5px] text-fg-muted max-sm:hidden lg:gap-[18px]">
                            {counts.map(({ group, label, icon, checks: own }) => (
                                <li key={group} title={label} className="flex items-center gap-1.5 whitespace-nowrap">
                                    <Icon name={icon} size={14} />
                                    <span className="max-md:sr-only">{label}</span>
                                    <span className="num">{own.length}</span>
                                </li>
                            ))}
                        </ul>
                    )}
                    <ChevronRight
                        size={16}
                        aria-hidden="true"
                        className="ui-chevron shrink-0 text-fg-muted group-open:rotate-90"
                    />
                    {tiles && (
                        <ul className="-mx-4 grid basis-[calc(100%+32px)] grid-cols-5 gap-2 px-4 pb-4 group-open:hidden max-sm:hidden">
                            {counts.map(({ group, label, icon, checks: own }) => (
                                <li
                                    key={group}
                                    className="flex h-9 min-w-0 items-center gap-[7px] rounded-lg border border-line bg-subtle px-2.5 text-[12.5px]"
                                >
                                    <Icon
                                        name={icon}
                                        size={16}
                                        className={cn(
                                            'max-md:hidden',
                                            !old && own.every((check) => check.state !== 'not_read')
                                                ? 'text-success-fg'
                                                : 'text-fg-muted',
                                        )}
                                    />
                                    <span className="flex-1 font-medium text-fg">{label}</span>
                                    <span className="num text-[12px] text-fg-muted">{own.length}</span>
                                </li>
                            ))}
                        </ul>
                    )}
                </summary>
                <div className="grid sm:grid-cols-2">
                    {groups.map(({ group, label, icon, checks: own }) => (
                        <section
                            key={group}
                            className="min-w-0 border-t border-line px-3.5 pt-3 pb-1.5 sm:px-4 sm:odd:not-last:border-r sm:last:odd:col-span-2"
                        >
                            <h3 className="flex items-center gap-2 pb-1 text-[13px] leading-[18px] font-semibold text-fg">
                                <Icon name={icon} size={16} className="text-fg-2" />
                                {label}
                            </h3>
                            {own.map((check) => (
                                <CheckRow key={check.key} check={check} />
                            ))}
                        </section>
                    ))}
                </div>
            </details>
        </Card>
    );
}
