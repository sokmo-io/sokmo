import { useEffect, useRef, useState, type ReactNode } from 'react';

import { AccountSwitch, WhichTheme } from '@/components/appearance/AccountTheme';
import { Became, ColourField, ColourInHeading } from '@/components/appearance/ColourField';
import { Die, rollDie } from '@/components/appearance/Die';
import { ExportTheme } from '@/components/appearance/ExportTheme';
import { ImportTheme } from '@/components/appearance/ImportTheme';
import { KeepTrial } from '@/components/appearance/KeepTrial';
import { RenameTheme } from '@/components/appearance/RenameTheme';
import { CardPicture, CornerPicture, MenuPicture, ThemePicture } from '@/components/appearance/ThemePicture';
import { Button } from '@/components/Button';
import { Card, CardHeader, CardBody } from '@/components/Card';
import { ChoiceBadge } from '@/components/ChoiceBadge';
import { Field, TextInput } from '@/components/Field';
import { Icon } from '@/components/Icon';
import { Check, Copy, Download, Moon, Pencil, Plus, Sun, Trash, Upload } from '@/components/icons';
import { Menu } from '@/components/Menu';
import { Switch } from '@/components/SiteSettingsFields';
import { useOwnThemes } from '@/hooks/useAccountTheme';
import {
    addTheme,
    chooseOwn,
    chooseTheme,
    editTheme,
    ownTheme,
    pickedTheme,
    removeTheme,
    resetLook,
    surpriseMe,
    undoTheme,
    useLook,
    useTheme,
} from '@/hooks/useTheme';
import { SettingsLayout } from '@/layouts/SettingsLayout';
import { cn } from '@/lib/cn';
import { formatList, formatNumber } from '@/lib/format';
import {
    cardStyles,
    derive,
    menuLook,
    movedAccent,
    readyAccents,
    readyThemes,
    withoutKey,
    type CardStyle,
    type MenuColour,
    type Move,
    type OwnTheme,
    type Theme,
} from '@/lib/theme';
import { freeName, MOST_THEMES, nameProblem } from '@/lib/themeFile';
import { notify } from '@/lib/toasts';

const styleNames: Record<CardStyle, string> = { flat: 'Flat', outlined: 'Outlined', raised: 'Raised' };
const cornerNames = [
    ['Sharp', 'sharp'],
    ['Normal', undefined],
    ['Rounder', 'round'],
] as const;

export default function Appearance({ themes }: { themes: OwnTheme[] }) {
    const { state, kept, base, theme, trial, canUndo, canReset } = useLook();
    const [mode, setMode] = useTheme();
    const [importing, setImporting] = useState(false);
    const [exporting, setExporting] = useState<{ theme: Theme; own: boolean } | null>(null);
    const [renaming, setRenaming] = useState<OwnTheme | null>(null);
    // The button is gone once it is pressed, so its place in the page goes on to the card it opened.
    const [started, setStarted] = useState(0);
    useEffect(() => {
        const title = started ? document.getElementById('own') : null;
        if (!title) return;
        title.tabIndex = -1;
        title.focus();
    }, [started]);
    const die = useRef<SVGSVGElement>(null);
    const pick = state[base];
    const own = pick.id === 'own';
    const device = mode === 'system';
    const mine = useOwnThemes(themes, kept);
    const names = mine.map((one) => one.name);
    const full = mine.length >= MOST_THEMES;
    /** While the panel follows the device, a theme waits for the other half of the day. Only one shows, so only one is
        chosen, and both say when they show. */
    const when = (is: (one: typeof pick) => boolean) => {
        if (!device) return undefined;
        return is(state.dark) ? 'Night' : is(state.light) ? 'Day' : undefined;
    };
    const start = (add: () => void) => {
        add();
        setStarted(started + 1);
    };
    return (
        <SettingsLayout title="Appearance">
            <WhichTheme />
            <Card as="section" aria-labelledby="themes">
                <CardHeader
                    id="themes"
                    icon="palette"
                    title="Theme"
                    className="max-sm:flex-nowrap"
                    actions={
                        <div className="flex gap-1.5 max-[359px]:[&_svg]:hidden">
                            <Button
                                size="sm"
                                variant="invisible"
                                icon="rollback"
                                // Not `disabled`: the last step back would drop the focus of the keyboard.
                                aria-disabled={!canUndo || undefined}
                                onClick={undoTheme}
                                className="aria-disabled:cursor-not-allowed aria-disabled:opacity-45 max-sm:pl-2.5 max-sm:[&_svg]:hidden"
                            >
                                Undo
                            </Button>
                            <Button size="sm" variant="default" icon={Download} onClick={() => setImporting(true)}>
                                Import
                            </Button>
                            <Button
                                size="sm"
                                variant="default"
                                icon={Upload}
                                onClick={() => setExporting({ theme, own })}
                            >
                                Export
                            </Button>
                        </div>
                    }
                />
                <div
                    role="group"
                    aria-labelledby="themes"
                    className="grid grid-cols-2 gap-2.5 px-4 min-[1200px]:grid-cols-3"
                >
                    {readyThemes.map(({ id, ...ready }) => (
                        <Tile
                            key={id}
                            on={pick.id === id}
                            when={when((one) => one.id === id)}
                            theme={{
                                ...ready,
                                accent: state.accent ?? ready.accent,
                                corners: state.corners,
                                menu: state.menu,
                            }}
                            badge={id === 'raised'}
                            onClick={() => chooseTheme(id)}
                        />
                    ))}
                    <div className="grid min-h-32 grid-rows-2 gap-2.5">
                        <Start
                            icon={<Plus size={18} aria-hidden="true" className="text-fg-muted" />}
                            disabled={full}
                            onClick={() => start(() => ownTheme(freeName('My theme', names)))}
                        >
                            Make your own
                        </Start>
                        <Start
                            id="surprise"
                            icon={<Die ref={die} />}
                            on={trial !== null}
                            // Drawing the page takes longer than the first half of the roll.
                            onClick={() => surpriseMe(names, () => rollDie(die.current))}
                        >
                            Surprise me
                        </Start>
                    </div>
                </div>
                <KeepTrial theme={trial} names={names} />
                {mine.length > 0 && (
                    <>
                        <div className="flex items-baseline justify-between gap-3 px-4 pt-5 pb-2">
                            <h3 id="mine" className="text-[13px] font-medium">
                                Your themes
                            </h3>
                            {mine.length > 1 && (
                                <span className="nums text-[12px] text-fg-muted">
                                    {mine.length} of {MOST_THEMES}
                                </span>
                            )}
                        </div>
                        {mine.length > MOST_THEMES && (
                            <p role="status" className="px-4 pb-2.5 text-[12.5px] text-attention-fg">
                                Your account keeps {MOST_THEMES}. Remove {formatNumber(mine.length - MOST_THEMES)}, or
                                the newest stays only in this browser.
                            </p>
                        )}
                        <div
                            role="group"
                            aria-labelledby="mine"
                            className="grid grid-cols-2 gap-2.5 px-4 min-[1200px]:grid-cols-3"
                        >
                            {mine.map((one) => (
                                <div key={one.key} data-key={one.key} className="relative grid min-w-0">
                                    <Tile
                                        on={pick.id === 'own' && pick.theme.key === one.key}
                                        when={when((now) => now.id === 'own' && now.theme.key === one.key)}
                                        theme={one}
                                        own
                                        onClick={() => chooseOwn(one)}
                                    />
                                    <Menu
                                        label={`More for ${one.name}`}
                                        className="absolute! right-1.5 bottom-[7px]"
                                        items={[
                                            { label: 'Rename', icon: Pencil, onSelect: () => setRenaming(one) },
                                            {
                                                label: 'Make a copy',
                                                icon: Copy,
                                                disabled: full,
                                                detail: full ? `You have ${MOST_THEMES} themes.` : undefined,
                                                onSelect: () =>
                                                    start(() =>
                                                        addTheme({
                                                            ...withoutKey(one),
                                                            name: freeName(one.name, names),
                                                        }),
                                                    ),
                                            },
                                            {
                                                label: 'Export',
                                                icon: Upload,
                                                onSelect: () => setExporting({ theme: one, own: true }),
                                            },
                                            {
                                                label: 'Remove',
                                                icon: Trash,
                                                danger: true,
                                                onSelect: () => {
                                                    const back = removeTheme(one);
                                                    notify('success', `Removed ${one.name}.`, {
                                                        action: { label: 'Undo', onSelect: back },
                                                    });
                                                },
                                            },
                                        ]}
                                    />
                                </div>
                            ))}
                        </div>
                    </>
                )}
                <div className="flex flex-col gap-4 px-4 pt-4 pb-4">
                    <Switch
                        label="Follow this device"
                        description={
                            device
                                ? `${pickedTheme(state, 'light').name} by day, ${pickedTheme(state, 'dark').name} at night.`
                                : 'One theme by day and one at night.'
                        }
                        checked={device}
                        onChange={(on) => setMode(on ? 'system' : base)}
                    />
                    <AccountSwitch />
                    <div className="flex items-center justify-between gap-4 border-t border-line pt-4">
                        <div className="min-w-0">
                            <p className="text-[13px] font-medium">Sokmo’s default look</p>
                            <p className="text-[12.5px] text-fg-muted">Back to Raised. Your own themes stay.</p>
                        </div>
                        <Button
                            size="sm"
                            variant="default"
                            // Not `disabled`: the press itself would drop the focus of the keyboard.
                            aria-disabled={!canReset || undefined}
                            onClick={() => canReset && resetLook()}
                            className="aria-disabled:cursor-not-allowed aria-disabled:opacity-45"
                        >
                            Reset
                        </Button>
                    </div>
                </div>
            </Card>
            <div className="grid min-w-0 gap-3.5 min-[1400px]:grid-cols-2">
                {own ? (
                    <OwnTheme
                        tried={trial !== null}
                        key={pick.theme.key}
                        theme={theme}
                        others={mine.filter((one) => one.key !== pick.theme.key).map((one) => one.name)}
                    />
                ) : (
                    <Accent theme={theme} />
                )}
                <Card as="section" aria-labelledby="cards" className="@container">
                    <CardHeader id="cards" icon="grid" title="Cards" />
                    <CardBody role="group" aria-labelledby="cards" className="grid grid-cols-3 gap-2.5">
                        {cardStyles.map((cards) => (
                            <Choice key={cards} on={theme.cards === cards} onClick={() => editTheme({ cards })}>
                                <CardPicture theme={{ ...theme, cards }} own={own} />
                                <Name on={theme.cards === cards} third>
                                    {styleNames[cards]}
                                </Name>
                            </Choice>
                        ))}
                    </CardBody>
                    {own && (
                        <div className="px-4 pb-4 max-[1399px]:hidden">
                            <Sample />
                        </div>
                    )}
                </Card>
                <Card as="section" aria-labelledby="corners" className="@container">
                    <CardHeader id="corners" icon="grid" title="Corners" />
                    <CardBody role="group" aria-labelledby="corners" className="grid grid-cols-3 gap-2.5">
                        {cornerNames.map(([label, corners]) => (
                            <Choice key={label} on={theme.corners === corners} onClick={() => editTheme({ corners })}>
                                <CornerPicture theme={{ ...theme, corners }} own={own} />
                                <Name on={theme.corners === corners} third>
                                    {label}
                                </Name>
                            </Choice>
                        ))}
                    </CardBody>
                </Card>
                <MenuCard theme={theme} own={own} />
            </div>
            <ImportTheme open={importing} onClose={() => setImporting(false)} names={names} onAdd={addTheme} />
            <RenameTheme theme={renaming} names={names} onClose={() => setRenaming(null)} />
            <ExportTheme
                theme={exporting?.theme ?? null}
                own={exporting?.own ?? false}
                onClose={() => setExporting(null)}
            />
        </SettingsLayout>
    );
}

/** Half a tile: a theme that is not there yet. */
function Start({
    id,
    icon,
    on = false,
    disabled,
    onClick,
    children,
}: {
    id?: string;
    icon: ReactNode;
    on?: boolean;
    disabled?: boolean;
    onClick: () => void;
    children: ReactNode;
}) {
    return (
        <button
            type="button"
            id={id}
            disabled={disabled}
            onClick={onClick}
            className={cn(
                'ui-press flex min-w-0 items-center justify-center gap-2 rounded-lg border px-2 text-[13px] font-medium focus-visible:outline-fg disabled:text-fg-muted max-[359px]:flex-col max-[359px]:gap-1',
                on
                    ? 'border-accent-fg bg-accent-muted text-fg'
                    : 'border-dashed border-line-strong text-fg-2 enabled:hover:bg-hover enabled:hover:text-fg',
            )}
        >
            {icon}
            {children}
        </button>
    );
}

/** The chosen one is softly tinted with a thin bright edge, as everywhere. Focus is a frame apart from it, in the
    colour of the words, so that it never looks like a second one that is chosen. */
function Choice({ on, onClick, children }: { on: boolean; onClick: () => void; children: ReactNode }) {
    return (
        <button
            type="button"
            aria-pressed={on}
            onClick={onClick}
            className={cn(
                'relative min-w-0 rounded-lg border p-1.5 focus-visible:outline-fg text-left transition-[border-color,background-color] duration-[120ms]',
                on ? 'border-accent-fg bg-accent-muted' : 'border-line bg-subtle hover:border-line-strong',
            )}
        >
            {children}
        </button>
    );
}

/** `third`: one of three in a row. Where that is narrow, the mark goes under the name, for all three alike. */
function Name({
    on,
    menu = false,
    third = false,
    children,
}: {
    on: boolean;
    menu?: boolean;
    third?: boolean;
    children: ReactNode;
}) {
    return (
        <span
            className={cn(
                'flex items-center gap-1.5 px-1 pt-1.5',
                // Room for the button of the menu, which stands beside it and not in it.
                menu ? 'min-h-[34px] pr-[34px] pointer-coarse:min-h-10 pointer-coarse:pr-10' : 'min-h-7',
                third && 'whitespace-nowrap @max-[340px]:flex-col @max-[340px]:px-0 @max-[340px]:pb-1',
            )}
        >
            <span
                className={cn(
                    'flex min-w-0 flex-1 items-center gap-1.5 text-[13px] font-medium',
                    on ? 'text-fg' : 'text-fg-2',
                )}
            >
                {children}
            </span>
            <span
                aria-hidden="true"
                className={cn(
                    'grid size-3.5 shrink-0 place-items-center rounded-full border',
                    on ? 'border-accent-fg' : 'border-fg-subtle',
                )}
            >
                {on && <i className="size-1.5 rounded-full bg-accent-fg" />}
            </span>
        </span>
    );
}

function Tile({
    on,
    theme,
    own,
    badge,
    when,
    onClick,
}: {
    on: boolean;
    theme: Theme;
    own?: boolean;
    badge?: boolean;
    when?: 'Day' | 'Night';
    onClick: () => void;
}) {
    const When = theme.base === 'dark' ? Moon : Sun;
    return (
        <Choice on={on} onClick={onClick}>
            <ThemePicture theme={theme} own={own} />
            <Name on={on} menu={own}>
                {/* An own theme has a button there too, so on a phone its name needs the room. */}
                <When size={14} aria-hidden="true" className={cn('shrink-0 text-fg-muted', own && 'max-sm:hidden')} />
                <span title={theme.name} className="-my-1 truncate py-1">
                    {theme.name}
                </span>
                <span className="sr-only">, {theme.base}</span>
            </Name>
            {(when || badge) && (
                // On the picture, so that the name keeps its room on a phone.
                <span className="absolute top-3 right-3 flex rounded-full bg-panel">
                    {when ? (
                        <span className="inline-flex h-[18px] items-center gap-1 rounded-full border border-line-strong px-1.5 text-[11px] leading-none font-medium text-fg">
                            <When size={12} aria-hidden="true" />
                            {when}
                        </span>
                    ) : (
                        <ChoiceBadge mark="suggested" />
                    )}
                </span>
            )}
        </Choice>
    );
}

/** The six ready accents, and the note about the one that shows. */
function Accents({ value }: { value: string }) {
    return (
        <div role="group" aria-label="Accent" className="flex shrink-0 gap-2">
            {readyAccents.map(({ name, colour }) => (
                <button
                    key={colour}
                    type="button"
                    aria-label={name}
                    aria-pressed={value === colour}
                    title={name}
                    onClick={() => editTheme({ accent: colour })}
                    className="tap-compact ui-press -m-[3px] grid size-8 place-items-center rounded-full pointer-coarse:m-0 max-sm:m-0 max-sm:size-9"
                >
                    {/* The dot is smaller than the button, which is as tall as the field beside it. */}
                    <span
                        style={{ background: colour }}
                        className={cn(
                            'grid size-[26px] place-items-center rounded-full ring-offset-2 ring-offset-panel pointer-coarse:size-8 max-sm:size-9',
                            value === colour && 'ring-2 ring-fg-2',
                        )}
                    >
                        {value === colour && <Check size={16} aria-hidden="true" className="text-[#0b0d10]" />}
                    </span>
                </button>
            ))}
        </div>
    );
}

/** The side menu, and the bar at the bottom of a phone. */
function MenuCard({ theme, own }: { theme: Theme; own: boolean }) {
    const { menu } = theme;
    const colour = menu && menu !== 'accent' ? menu : null;
    // What "Custom" starts with, and comes back to.
    const [last, setLast] = useState<MenuColour>(colour ?? '#14213a');
    if (colour && colour !== last) setLast(colour);
    const [typo, setWrong] = useState(false);
    const wrong = typo && colour !== null;
    const moved = menuLook(theme)?.moved;
    const ways = [
        ['Quiet', undefined, !menu],
        ['Accent', 'accent', menu === 'accent'],
        ['Custom', last, colour !== null],
    ] as const;
    return (
        <Card as="section" aria-labelledby="menu-colour">
            <CardHeader
                id="menu-colour"
                icon="sidebar"
                title="Menu"
                actions={
                    colour && (
                        <ColourInHeading
                            label="Menu colour"
                            value={colour}
                            describedBy={wrong || moved ? 'menu-note' : undefined}
                            onWrong={setWrong}
                            onChange={(next) => editTheme({ menu: next as MenuColour }, 'menu')}
                        />
                    )
                }
            />
            <div className="@container">
                <div role="group" aria-labelledby="menu-colour" className="grid grid-cols-3 gap-2.5 px-4 pb-4">
                    {ways.map(([label, way, on]) => (
                        <Choice key={label} on={on} onClick={() => (setWrong(false), editTheme({ menu: way }))}>
                            <MenuPicture theme={{ ...theme, menu: way }} own={own} />
                            <Name on={on} third>
                                {label}
                            </Name>
                        </Choice>
                    ))}
                </div>
            </div>
            {(wrong || moved) && (
                <p
                    id="menu-note"
                    className={cn('-mt-1.5 px-4 pb-3.5 text-[12px]', wrong ? 'text-danger-fg' : 'text-fg-muted')}
                >
                    {wrong
                        ? 'Write it like #1a2b3c.'
                        : moved && `Made ${moved.now}, ${because[moved.why]}: ${moved.to}`}
                </p>
            )}
        </Card>
    );
}

function Accent({ theme }: { theme: Theme }) {
    const name = readyAccents.find((one) => one.colour === theme.accent)?.name ?? 'Your colour';
    return (
        <Card as="section" aria-labelledby="accent">
            <CardHeader id="accent" icon="palette" title="Accent" description={name} beside />
            <CardBody className="grid grid-cols-1 gap-4 sm:grid-cols-[minmax(0,1fr)_minmax(0,10.5rem)]">
                <div className="flex min-w-0 flex-col gap-4">
                    <Accents value={theme.accent} />
                    <div className="sm:max-w-52">
                        <AccentField theme={theme} />
                    </div>
                </div>
                <Sample />
            </CardBody>
        </Card>
    );
}

/** Where the accent shows: the open page in the menu, the main button, a link and the field you are in. */
function Sample() {
    return (
        <div
            aria-hidden="true"
            className="flex flex-col justify-between gap-3 rounded-md border border-line bg-canvas p-3 text-[12.5px]"
        >
            <span className="flex h-8 items-center gap-2 rounded-md bg-accent-muted px-2 font-medium">
                <Icon name="site" size={16} className="text-accent-fg" />
                Sites
            </span>
            <span className="flex h-8 items-center rounded-md bg-control px-2.5 text-fg-2 outline-2 outline-ring">
                shop.example.com
            </span>
            <span className="flex items-center justify-between gap-2">
                <span className="text-accent-fg">All sites</span>
                <span className="flex h-7 items-center rounded-md bg-accent px-3 font-medium text-fg-on-accent">
                    Deploy
                </span>
            </span>
        </div>
    );
}

function AccentField({ theme, own = false }: { theme: Theme; own?: boolean }) {
    const { like, neutral } = derive(theme, own);
    const moved = movedAccent(theme, own);
    return (
        <ColourField
            label="Accent colour"
            value={theme.accent}
            note={
                (moved.length > 0 || like || neutral) && (
                    <span className="flex flex-col gap-1">
                        {moved.map(({ parts, colour }) => (
                            <Became key={colour} colour={colour}>
                                {formatList(parts).replace(/^./, (first) => first.toUpperCase())}{' '}
                                {parts[0] === 'the main button' ? 'uses' : 'use'} {colour}
                                {neutral || moved.length > 1 ? '.' : ', so that all can be read.'}
                            </Became>
                        ))}
                        {!neutral && moved.length > 1 && <span>Changed so that all can be read.</span>}
                        {like && <span>Looks like the colour for “{like}”.</span>}
                        {neutral && 'The main button stays neutral.'}
                    </span>
                )
            }
            onChange={(accent) => editTheme({ accent }, 'accent')}
        />
    );
}

const because: Record<Move['why'], string> = {
    read: 'so that all words can be read',
    calm: 'so that warnings stand out',
    apart: 'so that cards stand out',
};

function OwnTheme({ theme, others, tried }: { theme: Theme; others: string[]; tried: boolean }) {
    const { moved, text } = derive(theme, true);
    const [name, setName] = useState(theme.name);
    const [shown, setShown] = useState(theme.name);
    if (shown !== theme.name) {
        setShown(theme.name);
        setName(theme.name);
    }
    const note = (part: Move['part']) => {
        const move = moved.find((one) => one.part === part);
        return move && `Made ${move.now}, ${because[move.why]}: ${move.to}`;
    };
    return (
        <Card as="section" aria-labelledby="own">
            <CardHeader
                id="own"
                icon="palette"
                title={tried ? 'Colours' : 'Your own theme'}
                description={<span className="nums">Text contrast {formatNumber(text, 1)}:1</span>}
                beside
            />
            <CardBody className="flex flex-col gap-4">
                {/* One that is tried out has its name beside Keep. */}
                {!tried && (
                    <Field label="Name" error={name === theme.name ? undefined : nameProblem(name, others)}>
                        {({ id, describedBy, invalid }) => (
                            <TextInput
                                id={id}
                                value={name}
                                maxLength={40}
                                aria-describedby={describedBy}
                                aria-invalid={invalid || undefined}
                                autoComplete="off"
                                onChange={(event) => {
                                    setName(event.target.value);
                                    if (!nameProblem(event.target.value, others)) {
                                        setShown(event.target.value);
                                        editTheme({ name: event.target.value }, 'name');
                                    }
                                }}
                            />
                        )}
                    </Field>
                )}
                <div className="grid grid-cols-1 gap-x-3 gap-y-4 min-[400px]:grid-cols-2">
                    <ColourField
                        label="Page"
                        value={theme.page}
                        note={note('page')}
                        onChange={(page) => editTheme({ page }, 'page')}
                    />
                    <ColourField
                        label="Card"
                        value={theme.card}
                        note={note('card')}
                        onChange={(card) => editTheme({ card }, 'card')}
                    />
                    <div className="col-span-full flex flex-wrap items-start gap-3">
                        <div className="w-[calc(50%-6px)] min-w-44 max-sm:w-full">
                            <AccentField theme={theme} own />
                        </div>
                        <div className="sm:pt-[27px]">
                            <Accents value={theme.accent} />
                        </div>
                    </div>
                </div>
            </CardBody>
        </Card>
    );
}
