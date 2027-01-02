import { useState, type ReactNode } from 'react';

import { Dialog } from '@/components/Dialog';
import { control } from '@/components/Field';
import { Icon } from '@/components/Icon';
import { Grid, Plus, Refresh, Warning, type GlyphComponent } from '@/components/icons';
import { StatusMark } from '@/components/StatusLed';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { formatNear } from '@/lib/format';
import { canChoose, extensionSections, neededBy, searchNote, type ExtensionSection } from '@/lib/phpExtensions';
import type { PhpExtension, PhpExtensions, SiteDetail } from '@/types/models';

import type { Change } from './ChangeExtensions';
import { ExtensionMark, groupIcons, MarkTile } from './ExtensionMark';

const iconOf = (key: ExtensionSection['key']): GlyphComponent => (key === 'missing' ? Warning : groupIcons[key]);

/** Every PHP extension that Sokmo knows, by what it is for. */
export function ExtensionPicker({
    open,
    close,
    all,
    site,
    version,
    until,
    choose,
    retry,
}: {
    open: boolean;
    close: () => void;
    all: PhpExtensions;
    site: SiteDetail;
    version: string;
    until?: string;
    /** Null when nothing can change now. */
    choose: ((change: Change) => void) | null;
    /** For one that PHP does not load. */
    retry: (id: string) => void;
}) {
    const roomy = useRoomy();
    const [search, setSearch] = useState('');
    const [group, setGroup] = useState<ExtensionSection['key'] | null>(null);
    const groups = extensionSections(all);
    const found = extensionSections(all, search);
    const shown = roomy && group ? found.filter(({ key }) => key === group) : found;
    const note = searchNote(all, search);

    return (
        <Dialog
            open={open}
            onClose={close}
            title="Find an extension"
            description={`Only ${site.name} gets it. Sokmo checks it beside the running site first.`}
            closeButton
            className="pick-sheet lg:overflow-hidden lg:pb-0 lg:open:flex lg:open:flex-col lg:*:min-h-0 lg:*:flex-1 lg:*:pb-0 h-[min(620px,calc(100dvh-4rem))] w-[min(960px,calc(100vw-2rem))] max-lg:h-[88dvh]"
        >
            <div className="relative">
                <Icon
                    name="search"
                    size={14}
                    className="pointer-events-none absolute top-1/2 left-3 -translate-y-1/2 text-fg-muted"
                />
                <input
                    type="search"
                    value={search}
                    data-autofocus={roomy ? '' : undefined}
                    onChange={(event) => {
                        setSearch(event.target.value);
                        setGroup(null);
                    }}
                    placeholder="Name, or what it is for"
                    aria-label="Search the PHP extensions"
                    autoComplete="off"
                    autoCapitalize="none"
                    spellCheck={false}
                    enterKeyHint="done"
                    className={cn(control, 'pl-8')}
                />
            </div>
            <div className="-mx-4 flex min-h-0 flex-1 border-t border-line-muted sm:-mx-5">
                {roomy && (
                    <nav aria-label="What it is for" className="w-[244px] shrink-0 overflow-y-auto p-2">
                        <GroupButton
                            icon={Grid}
                            title="All"
                            count={all.list.length}
                            pressed={group === null}
                            onClick={() => setGroup(null)}
                        />
                        {groups.map(({ key, title, rows }) => (
                            <GroupButton
                                key={key}
                                icon={iconOf(key)}
                                title={title}
                                count={rows.length}
                                pressed={group === key}
                                onClick={() => {
                                    setGroup(key);
                                    setSearch('');
                                }}
                            />
                        ))}
                    </nav>
                )}
                <div
                    key={group}
                    className="min-w-0 flex-1 overflow-y-auto overscroll-contain px-4 pb-[max(1rem,env(safe-area-inset-bottom))] sm:border-l sm:border-line-muted"
                >
                    {shown.map((section) => (
                        <section key={section.key}>
                            <h3 className="flex items-center gap-2 pt-4 pb-2 text-[13px] leading-5 font-medium text-fg">
                                {section.title}
                                {section.key === 'basics' && (
                                    <span className="text-[12px] leading-4 font-normal text-fg-muted">
                                        Laravel or Sokmo needs them
                                    </span>
                                )}
                                {section.key === 'octane' && (
                                    <span className="text-[12px] leading-4 font-normal text-fg-muted">
                                        They come with it
                                    </span>
                                )}
                            </h3>
                            <ul className="grid gap-2 md:grid-cols-2">
                                {section.rows.map((one) => (
                                    <li key={one.id} className="flex min-w-0 md:last:odd:col-span-2">
                                        <Choice
                                            one={one}
                                            missing={section.key === 'missing'}
                                            version={version}
                                            until={until}
                                            choose={choose}
                                            retry={retry}
                                        />
                                    </li>
                                ))}
                            </ul>
                        </section>
                    ))}
                    <p role="status" className="pt-4 text-[12.5px] leading-[18px] text-pretty text-fg-2 empty:hidden">
                        {note ?? (shown.length === 0 && `Sokmo has no PHP extension with “${search.trim()}”.`)}
                    </p>
                </div>
            </div>
        </Dialog>
    );
}

function GroupButton({
    icon,
    title,
    count,
    pressed,
    onClick,
}: {
    icon: GlyphComponent;
    title: string;
    count: number;
    pressed: boolean;
    onClick: () => void;
}) {
    return (
        <button
            type="button"
            aria-pressed={pressed}
            onClick={onClick}
            className={cn(
                'focus-inset flex min-h-8 w-full items-center gap-2.5 rounded-md px-2 py-1.5 text-left text-[12.5px] leading-4',
                pressed ? 'bg-selected font-medium text-fg' : 'text-fg-2 hover:bg-hover hover:text-fg',
            )}
        >
            <Icon name={icon} size={16} className={pressed ? 'text-accent-fg' : 'text-fg-muted'} />
            <span className="min-w-0 flex-1">{title}</span>
            <span className="text-[11.5px] text-fg-muted tabular-nums">{count}</span>
        </button>
    );
}

/** What stands at the right of a choice, and what its press does. */
function Choice({
    one,
    missing,
    version,
    until,
    choose,
    retry,
}: {
    one: PhpExtension;
    missing: boolean;
    version: string;
    until?: string;
    choose: ((change: Change) => void) | null;
    retry: (id: string) => void;
}) {
    const can = choose && canChoose(one) && (one.on || one.available);
    const gone = canChoose(one) && !one.on && !one.available;
    const by = neededBy(one);
    const line: ReactNode = one.failing
        ? `PHP does not load it.${can ? ' Press to try again.' : ''}`
        : gone
          ? `Not there for PHP ${version}`
          : one.kind === 'temporary' && one.on && until
            ? `On until ${formatNear(until)}`
            : one.everywhere && !one.on
              ? 'On for the whole server'
              : by && canChoose(one)
                ? `For ${by}`
                : null;
    const inside = (
        <>
            <MarkTile>
                <ExtensionMark one={one} size={20} />
            </MarkTile>
            <span className="grid min-w-0 flex-1 gap-0.5">
                <span className="flex min-w-0 flex-wrap items-baseline gap-x-2 text-[13px] leading-5 font-semibold text-fg">
                    {one.name}
                    {one.called !== one.name && (
                        <code className="text-[11px] leading-4 font-normal text-fg-muted">{one.called}</code>
                    )}
                </span>
                <span className="text-[12px] leading-4 text-pretty text-fg-muted">{one.about}</span>
                {line && (
                    <span
                        className={cn(
                            'text-[12px] leading-4 [overflow-wrap:anywhere]',
                            one.failing ? 'text-danger-fg' : 'text-fg-2',
                        )}
                    >
                        {line}
                    </span>
                )}
            </span>
            {canChoose(one) && one.on && !one.failing && (
                <span className="flex shrink-0 items-center gap-1.5 self-start pt-0.5 text-[12px] leading-4 text-success-fg">
                    <StatusMark tone="ok" size={8} pulse={false} />
                    On
                </span>
            )}
            {can && (!one.on || one.failing) && (
                <Icon name={one.on ? Refresh : Plus} size={16} className="shrink-0 text-fg-muted" />
            )}
        </>
    );
    const look = cn(
        'flex min-w-0 flex-1 items-center gap-3 rounded-lg border p-2.5 text-left',
        one.failing
            ? 'border-danger-line bg-danger-muted'
            : missing
              ? 'border-attention-line bg-attention-muted'
              : 'border-line',
        gone && 'border-dashed',
    );
    if (!can) return <div className={look}>{inside}</div>;
    return (
        <button
            type="button"
            aria-haspopup={one.failing ? undefined : 'dialog'}
            aria-label={one.failing ? `Try ${one.called} again` : `${one.on ? 'Remove' : 'Add'} ${one.called}`}
            onClick={() => {
                if (one.failing) retry(one.id);
                else choose(one.on ? { remove: [one.id] } : { add: [one.id] });
            }}
            className={cn(look, 'ui-lift hover:border-line-strong hover:bg-hover')}
        >
            {inside}
        </button>
    );
}
