import { useId, useState, type ReactNode } from 'react';

import { Card } from '@/components/Card';
import { control } from '@/components/Field';
import { Icon } from '@/components/Icon';
import { ChevronRight } from '@/components/icons';
import { Switch } from '@/components/Switch';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { plural } from '@/lib/format';
import { aboutMore, COMMANDS, sayValue, withMore, withPhp } from '@/lib/phpValues';
import type { PhpMore, PhpSettings, PhpValues } from '@/types/models';

import { Amount, Back, Custom, PhoneRow } from './Rows';

const onOff = (on: boolean) => (on ? 'On' : 'Off');

/** Whether web pages may start programs, and the values that few apps need, closed until somebody looks for one. */
export function MoreSettings({
    values,
    draft,
    locked,
    change,
}: {
    values: PhpValues;
    draft: PhpSettings;
    locked: boolean;
    change: (next: (now: PhpSettings) => PhpSettings) => void;
}) {
    const { chosen, usual, more } = values;
    const [open, setOpen] = useState(false);
    const [search, setSearch] = useState('');
    const list = useId();
    const blocked = draft.block_commands ?? false;
    const wasBlocked = chosen.block_commands ?? false;
    const block = (on: boolean) => change((now) => withPhp(now, 'block_commands', on || undefined, usual));
    const changed = Object.keys(draft.more ?? {}).length;

    const wanted = search.trim().toLowerCase();
    const isChosen = ({ ini }: PhpMore) => chosen.more?.[ini] !== undefined;
    // By what is saved, so a row stays where it is while somebody changes it.
    const rows = [...more.filter(isChosen), ...more.filter((one) => !isChosen(one))].filter(
        ({ name, ini }) => name.toLowerCase().includes(wanted) || ini.includes(wanted),
    );

    return (
        <Card as="section" aria-label="System commands and more PHP settings" className="divide-y divide-line-muted">
            <fieldset disabled={locked} className="min-w-0">
                <SwitchRow
                    icon
                    name={COMMANDS.name}
                    ini={COMMANDS.ini}
                    on={blocked}
                    custom={blocked && wasBlocked}
                    onChange={block}
                    back={
                        blocked !== wasBlocked && {
                            was: onOff(wasBlocked).toLowerCase(),
                            undo: () => block(wasBlocked),
                        }
                    }
                >
                    Web pages cannot start programs on the server. Laravel’s Process and mail through sendmail stop
                    working there. Workers, the scheduler and the terminal go on as before.
                </SwitchRow>
            </fieldset>
            <div>
                <button
                    type="button"
                    aria-expanded={open}
                    aria-controls={list}
                    onClick={() => setOpen(!open)}
                    className="focus-inset flex min-h-13 w-full items-center gap-3 px-4 py-2.5 text-left transition-colors duration-[120ms] hover:bg-hover"
                >
                    <Icon name="settings" className="text-fg-muted" />
                    <span className="flex min-w-0 flex-1 flex-wrap items-baseline gap-x-3">
                        <span className="text-[13px] leading-5 font-medium text-fg max-sm:text-[14px]">
                            More PHP settings
                        </span>
                        <span className="text-[12px] leading-4 text-fg-muted">
                            {changed > 0
                                ? `${changed} of ${more.length} changed`
                                : `${plural(more.length, 'value')} that few apps need, all on their default`}
                        </span>
                    </span>
                    <ChevronRight
                        size={16}
                        aria-hidden="true"
                        className={cn('ui-chevron shrink-0 text-fg-subtle', open && 'rotate-90')}
                    />
                </button>
                <div id={list} hidden={!open}>
                    {open && (
                        <div className="motion-safe:animate-fade-in">
                            <div className="relative px-4 pt-1 pb-3">
                                <Icon
                                    name="search"
                                    size={14}
                                    className="pointer-events-none absolute top-1/2 left-7 -translate-y-[calc(50%+4px)] text-fg-muted"
                                />
                                <input
                                    type="search"
                                    value={search}
                                    onChange={(event) => setSearch(event.target.value)}
                                    placeholder="Name, or as PHP calls it"
                                    aria-label="Search the PHP settings"
                                    autoComplete="off"
                                    spellCheck={false}
                                    className={cn(control, 'max-w-80 pl-8 max-sm:max-w-none')}
                                />
                            </div>
                            <fieldset
                                disabled={locked}
                                className="min-w-0 divide-y divide-line-muted border-t border-line-muted"
                            >
                                <legend className="sr-only">More PHP settings</legend>
                                {rows.map((one) => (
                                    <MoreRow
                                        key={one.ini}
                                        one={one}
                                        value={draft.more?.[one.ini] ?? one.usual}
                                        saved={chosen.more?.[one.ini] ?? one.usual}
                                        onChange={(value) => change((now) => withMore(now, one, value))}
                                    />
                                ))}
                            </fieldset>
                            <p
                                role="status"
                                className={cn('px-4 text-[12.5px] text-fg-2', rows.length === 0 && 'py-4')}
                            >
                                {rows.length === 0 && `Sokmo has no PHP setting with “${search.trim()}”.`}
                            </p>
                            <p className="border-t border-line-muted px-4 py-3 text-[11.5px] leading-4 text-pretty text-fg-muted">
                                Left out: where errors go, because Sokmo reads them there. OPcache, because Sokmo sets
                                it for each site. And open_basedir, because it slows PHP down and each site has its own
                                user already.
                            </p>
                        </div>
                    )}
                </div>
            </div>
        </Card>
    );
}

function MoreRow({
    one,
    value,
    saved,
    onChange,
}: {
    one: PhpMore;
    value: number;
    saved: number;
    onChange: (value: number) => void;
}) {
    const roomy = useRoomy();
    const about = aboutMore(one);
    const { name, ini, usual } = one;
    const custom = value !== usual && value === saved;
    if (one.switch) {
        return (
            <SwitchRow
                name={name}
                ini={ini}
                on={value === 1}
                custom={custom}
                onChange={(on) => onChange(Number(on))}
                back={value !== saved && { was: onOff(saved === 1).toLowerCase(), undo: () => onChange(saved) }}
            >
                {one.about}
            </SwitchRow>
        );
    }
    const limits: [number, number] = [one.least, one.most];
    if (!roomy) {
        return (
            <PhoneRow
                about={about}
                value={value}
                saved={saved}
                usual={usual}
                limits={limits}
                track={false}
                onChange={onChange}
            >
                {one.about}
            </PhoneRow>
        );
    }
    return (
        <Line
            name={<h3 className="contents">{name}</h3>}
            ini={ini}
            custom={custom}
            below={
                (value !== saved || value !== usual) && (
                    <Back
                        name={name}
                        was={value !== saved && sayValue(about, saved)}
                        usual={value !== usual && sayValue(about, usual)}
                        onUndo={() => onChange(saved)}
                        onDefault={() => onChange(usual)}
                    />
                )
            }
            field={<Amount about={about} value={value} limits={limits} onChange={onChange} />}
        >
            {one.about}
        </Line>
    );
}

function SwitchRow({
    icon = false,
    name,
    ini,
    on,
    custom,
    onChange,
    back,
    children,
}: {
    icon?: boolean;
    name: string;
    ini: string;
    on: boolean;
    custom: boolean;
    onChange: (on: boolean) => void;
    back: { was: string; undo: () => void } | false;
    children: ReactNode;
}) {
    const id = useId();
    return (
        <Line
            icon={icon}
            name={
                <label htmlFor={id} className="cursor-pointer">
                    {name}
                </label>
            }
            ini={ini}
            custom={custom}
            below={back && <Back name={name} was={back.was} usual={false} onUndo={back.undo} onDefault={back.undo} />}
            field={
                <label className="grid h-8 cursor-pointer place-items-center pointer-coarse:-my-1.5 pointer-coarse:h-11 pointer-coarse:w-11 pointer-coarse:justify-items-end">
                    <Switch id={id} checked={on} onCheckedChange={onChange} aria-describedby={`${id}-about`} />
                </label>
            }
        >
            <span id={`${id}-about`}>{children}</span>
        </Line>
    );
}

/** One setting on one line, and on two where there is less room. */
function Line({
    icon = false,
    name,
    ini,
    custom,
    below,
    field,
    children,
}: {
    icon?: boolean;
    name: ReactNode;
    ini: string;
    custom: boolean;
    below: ReactNode;
    field: ReactNode;
    children: ReactNode;
}) {
    const indent = icon && '@max-[56rem]:pl-7';
    return (
        <div className="@container px-4 py-2.5">
            <div className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-4 gap-y-1 pointer-coarse:gap-y-3 sm:grid-cols-[minmax(0,auto)_minmax(0,1fr)_auto] @min-[56rem]:grid-cols-[216px_minmax(0,1fr)_184px_minmax(176px,auto)] @min-[56rem]:gap-x-5 @min-[56rem]:gap-y-0">
                <div className="flex min-w-0 items-center gap-3 text-[13px] leading-5 font-medium text-fg max-sm:text-[14px] @min-[56rem]:row-span-2">
                    {icon && <Icon name="terminal" className="text-fg-muted" />}
                    <span className="flex min-w-0 flex-wrap items-center gap-x-2">
                        {name}
                        {custom && <Custom />}
                    </span>
                </div>
                <code
                    className={cn(
                        'text-[11px] leading-4 text-fg-muted [overflow-wrap:anywhere] max-sm:hidden @min-[56rem]:col-start-3 @min-[56rem]:row-start-1',
                        !below && '@min-[56rem]:row-span-2',
                    )}
                >
                    {ini}
                </code>
                <div className="flex justify-end @min-[56rem]:col-start-4 @min-[56rem]:row-span-2 @min-[56rem]:row-start-1">
                    {field}
                </div>
                <div
                    className={cn(
                        'col-span-2 text-[11.5px] leading-4 text-pretty text-fg-muted max-sm:text-[12px] @min-[56rem]:col-span-1 @min-[56rem]:col-start-2 @min-[56rem]:row-span-2 @min-[56rem]:row-start-1',
                        indent,
                    )}
                >
                    {children}
                </div>
                {below && (
                    <div
                        className={cn(
                            'text-[11.5px] leading-4 text-fg-muted max-sm:col-span-2 sm:text-right @min-[56rem]:col-start-3 @min-[56rem]:row-start-2 @min-[56rem]:text-left',
                            icon && 'max-sm:pl-7',
                        )}
                    >
                        {below}
                    </div>
                )}
            </div>
        </div>
    );
}
