import { useState, type ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Checkbox } from '@/components/Checkbox';
import { TextInput } from '@/components/Field';
import { ChevronRight } from '@/components/icons';
import { Segmented } from '@/components/Segmented';
import { cn } from '@/lib/cn';
import { formatNumber, plural } from '@/lib/format';
import { sectionsBy, type Sections, type SiteSection } from '@/lib/statusPages';
import type { StatusSiteOption } from '@/types/models';

/** From here on the list gets a search field. */
const MANY = 8;

interface SiteChooserProps {
    options: StatusSiteOption[];
    chosen: Set<string>;
    onChoose: (ids: string[], on: boolean) => void;
    /** What somebody came from: its section stands at the top, open. */
    start?: string[];
    startBy: Sections;
    /** The most that can be chosen. A larger section is opened, not ticked. */
    most?: number;
    invalid?: boolean;
    listClassName?: string;
    empty: ReactNode;
}

/** Ticks sites, one by one or a whole project or server at once. */
export function SiteChooser({
    options,
    chosen,
    onChoose,
    start = [],
    startBy,
    most = Infinity,
    invalid = false,
    listClassName,
    empty,
}: SiteChooserProps) {
    const [by, setBy] = useState<Sections>(startBy);
    const [search, setSearch] = useState('');
    /** The sections somebody opened, or closed, by hand. */
    const [opened, setOpened] = useState<Record<string, boolean>>({});
    const [first] = useState(() => new Set(start));
    const wanted = search.trim().toLowerCase();
    const found = options.filter((site) =>
        `${site.name} ${site.domain} ${site.project} ${site.server}`.toLowerCase().includes(wanted),
    );
    const begun = (section: SiteSection) => section.sites.some((site) => first.has(site.id));
    const sections = sectionsBy(by, found).sort((one, other) => Number(begun(other)) - Number(begun(one)));
    const split = sectionsBy(by, options).length > 1;
    const both = (['project', 'server'] as const).every((one) => sectionsBy(one, options).length > 1);
    // A long list starts closed, so a team with many servers sees them all at once.
    const open = (section: SiteSection) =>
        !split || wanted !== '' || (opened[section.id] ?? (options.length <= MANY || begun(section)));
    const all = found.length > 0 && found.every((site) => chosen.has(site.id));
    const some = found.some((site) => chosen.has(site.id));
    const clears = all || (some && found.length > most);

    if (options.length === 0) return <p className="text-[12.5px] text-fg-muted">{empty}</p>;
    return (
        <>
            {both && (
                <div className="flex">
                    <Segmented
                        filter={false}
                        label="Sort the sites into"
                        value={by}
                        onChange={setBy}
                        options={[
                            { value: 'project', label: 'By project' },
                            { value: 'server', label: 'By server' },
                        ]}
                    />
                </div>
            )}
            {options.length > MANY && (
                <TextInput
                    type="search"
                    aria-label="Search sites"
                    placeholder="Site, domain, project or server"
                    value={search}
                    onChange={(event) => setSearch(event.target.value)}
                />
            )}
            <div className="overflow-hidden rounded-md border border-line">
                <ul className={cn('overflow-y-auto', listClassName)}>
                    {sections.map((section) => {
                        const shown = open(section);
                        const count = section.sites.filter((site) => chosen.has(site.id)).length;
                        const toggle = () => setOpened((now) => ({ ...now, [section.id]: !shown }));
                        const label = (
                            <span className="flex min-w-0 flex-1 items-baseline justify-between gap-2">
                                <span className="truncate text-[12.5px] font-semibold text-fg">{section.name}</span>
                                <span className="shrink-0 text-[11.5px] text-fg-muted tabular-nums">
                                    {count > 0 && count < section.sites.length
                                        ? `${formatNumber(count)} of ${formatNumber(section.sites.length)}`
                                        : plural(section.sites.length, 'site')}
                                </span>
                            </span>
                        );
                        return (
                            <li key={section.id} className="border-line not-first:border-t">
                                {split && (
                                    <div className="flex items-stretch bg-sunken">
                                        {section.sites.length > most ? (
                                            <button
                                                type="button"
                                                tabIndex={-1}
                                                aria-hidden="true"
                                                disabled={wanted !== ''}
                                                onClick={toggle}
                                                className="flex min-w-0 flex-1 items-center py-2 pr-1 pl-3 text-left hover:bg-hover pointer-coarse:min-h-11"
                                            >
                                                {label}
                                            </button>
                                        ) : (
                                            <Row
                                                id={`choose-all-${section.id}`}
                                                checked={count === section.sites.length}
                                                indeterminate={count > 0 && count < section.sites.length}
                                                invalid={invalid}
                                                onChange={(on) =>
                                                    onChoose(
                                                        section.sites.map((site) => site.id),
                                                        on,
                                                    )
                                                }
                                                className="min-w-0 flex-1 pr-1"
                                            >
                                                {label}
                                            </Row>
                                        )}
                                        <button
                                            type="button"
                                            aria-expanded={shown}
                                            aria-label={`Sites of ${section.name}`}
                                            disabled={wanted !== ''}
                                            onClick={toggle}
                                            className="flex w-9 shrink-0 items-center justify-center text-fg-2 transition-colors duration-[120ms] focus-inset hover:bg-hover disabled:opacity-40 pointer-coarse:w-11"
                                        >
                                            <ChevronRight
                                                size={14}
                                                aria-hidden="true"
                                                className={cn('ui-chevron', shown && 'rotate-90')}
                                            />
                                        </button>
                                    </div>
                                )}
                                {shown && (
                                    <ul
                                        className={cn(
                                            'divide-y divide-line-muted',
                                            split && 'border-t border-line-muted',
                                        )}
                                    >
                                        {section.sites.map((site) => (
                                            <li key={site.id}>
                                                <Row
                                                    id={`choose-${site.id}`}
                                                    checked={chosen.has(site.id)}
                                                    invalid={invalid}
                                                    onChange={(on) => onChoose([site.id], on)}
                                                    className={split ? 'pl-8' : undefined}
                                                >
                                                    <span className="flex min-w-0 flex-col">
                                                        <span className="truncate text-[12.5px] font-medium text-fg">
                                                            {site.name}
                                                        </span>
                                                        <span className="truncate font-mono text-[11.5px] text-fg-muted">
                                                            {site.domain}
                                                        </span>
                                                    </span>
                                                </Row>
                                            </li>
                                        ))}
                                    </ul>
                                )}
                            </li>
                        );
                    })}
                    {found.length === 0 && (
                        <li className="px-3 py-2.5 text-[12.5px] text-fg-muted">
                            Nothing has “{search.trim()}” in its name.
                        </li>
                    )}
                </ul>
            </div>
            {options.length > 1 && (
                <div className="flex min-h-7 items-center justify-between gap-2 text-[12px] text-fg-muted">
                    <span role="status">
                        {options.length > most
                            ? `${formatNumber(chosen.size)} chosen, up to ${formatNumber(most)}`
                            : `${formatNumber(chosen.size)} of ${formatNumber(options.length)} chosen`}
                        {chosen.size > most && (
                            <span className="text-danger-fg">. Take {formatNumber(chosen.size - most)} off.</span>
                        )}
                    </span>
                    {(clears || found.length <= most) && (
                        <Button
                            size="sm"
                            variant="invisible"
                            disabled={found.length === 0}
                            onClick={() =>
                                onChoose(
                                    found.map((site) => site.id),
                                    !clears,
                                )
                            }
                        >
                            {clears ? 'Choose none' : 'Choose all'}
                        </Button>
                    )}
                </div>
            )}
        </>
    );
}

interface RowProps {
    id: string;
    checked: boolean;
    indeterminate?: boolean;
    invalid: boolean;
    onChange: (on: boolean) => void;
    className?: string;
    children: ReactNode;
}

function Row({ id, checked, indeterminate, invalid, onChange, className, children }: RowProps) {
    return (
        <label
            htmlFor={id}
            className={cn(
                'flex cursor-pointer items-center gap-2.5 px-3 py-2 transition-colors duration-[120ms] hover:bg-hover pointer-coarse:min-h-11',
                className,
            )}
        >
            <Checkbox
                id={id}
                checked={checked}
                indeterminate={indeterminate}
                aria-invalid={invalid}
                onCheckedChange={onChange}
            />
            {children}
        </label>
    );
}
