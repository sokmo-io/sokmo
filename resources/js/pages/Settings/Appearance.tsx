import { useEffect, useState, type ReactNode } from 'react';

import { AccountSwitch, WhichTheme } from '@/components/appearance/AccountTheme';
import { Became, ColourField } from '@/components/appearance/ColourField';
import { CopyTheme } from '@/components/appearance/CopyTheme';
import { PasteTheme } from '@/components/appearance/PasteTheme';
import { CardPicture, ThemePicture } from '@/components/appearance/ThemePicture';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { ChoiceBadge } from '@/components/ChoiceBadge';
import { Field, TextInput } from '@/components/Field';
import { Icon } from '@/components/Icon';
import { Check, Clipboard, Moon, Plus, Sun } from '@/components/icons';
import { Switch } from '@/components/SiteSettingsFields';
import {
    chooseTheme,
    editTheme,
    ownTheme,
    pickedTheme,
    takeTheme,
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
    isThemeName,
    movedAccent,
    readyAccents,
    readyThemes,
    type CardStyle,
    type Move,
    type Theme,
} from '@/lib/theme';

const styleNames: Record<CardStyle, string> = { flat: 'Flat', outlined: 'Outlined', raised: 'Raised' };

export default function Appearance() {
    const { state, base, theme, canUndo } = useLook();
    const [mode, setMode] = useTheme();
    const [pasting, setPasting] = useState(false);
    // The button is gone once it is pressed, so its place in the page goes on to the card it opened.
    const [started, setStarted] = useState(0);
    useEffect(() => {
        const title = started ? document.getElementById('own') : null;
        if (!title) return;
        title.tabIndex = -1;
        title.focus();
    }, [started]);
    const own = state[base].id === 'own';
    const device = mode === 'system';
    const chosen = (id: string) => (device ? state.dark.id === id || state.light.id === id : state[base].id === id);
    return (
        <SettingsLayout title="Appearance">
            <WhichTheme />
            <Card as="section" aria-labelledby="themes">
                <CardHeader
                    id="themes"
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
                            <Button size="sm" variant="default" icon={Clipboard} onClick={() => setPasting(true)}>
                                Paste
                            </Button>
                            <CopyTheme theme={theme} />
                        </div>
                    }
                />
                <div
                    role="group"
                    aria-labelledby="themes"
                    className="grid grid-cols-2 gap-2.5 px-4 pt-1 min-[1200px]:grid-cols-3"
                >
                    {readyThemes.map(({ id, ...ready }) => (
                        <Tile
                            key={id}
                            on={chosen(id)}
                            theme={{ ...ready, accent: state.accent ?? ready.accent }}
                            badge={id === 'raised'}
                            onClick={() => chooseTheme(id)}
                        />
                    ))}
                    {state.own ? (
                        <Tile on={chosen('own')} theme={state.own} own onClick={() => chooseTheme('own')} />
                    ) : (
                        <button
                            type="button"
                            onClick={() => {
                                ownTheme();
                                setStarted(started + 1);
                            }}
                            className="ui-press focus-inset flex min-h-32 flex-col items-center justify-center gap-2 rounded-lg border border-dashed border-line-strong p-2 text-[13px] font-medium text-fg-2 hover:bg-hover hover:text-fg"
                        >
                            <Plus size={20} aria-hidden="true" className="text-fg-muted" />
                            Make your own
                        </button>
                    )}
                </div>
                <div className="flex flex-col gap-4 px-4 pt-4 pb-4">
                    <Switch
                        label="Follow this device"
                        description={
                            device
                                ? `${pickedTheme(state, 'light').name} by day, ${pickedTheme(state, 'dark').name} in the dark.`
                                : 'One theme by day and one in the dark.'
                        }
                        checked={device}
                        onChange={(on) => setMode(on ? 'system' : base)}
                    />
                    <AccountSwitch />
                </div>
            </Card>
            <div className="grid min-w-0 gap-3.5 min-[1400px]:grid-cols-2">
                {own ? <OwnTheme theme={theme} /> : <Accent theme={theme} />}
                <Card as="section" aria-labelledby="cards">
                    <CardHeader id="cards" title="Cards" />
                    <div role="group" aria-labelledby="cards" className="grid grid-cols-3 gap-2.5 px-4 pt-1 pb-4">
                        {cardStyles.map((cards) => (
                            <Choice key={cards} on={theme.cards === cards} onClick={() => editTheme({ cards })}>
                                <CardPicture theme={{ ...theme, cards }} own={own} />
                                <Name on={theme.cards === cards}>{styleNames[cards]}</Name>
                            </Choice>
                        ))}
                    </div>
                    {own && (
                        <div className="px-4 pb-4 max-[1399px]:hidden">
                            <Sample />
                        </div>
                    )}
                </Card>
            </div>
            <PasteTheme open={pasting} onClose={() => setPasting(false)} onUse={takeTheme} />
        </SettingsLayout>
    );
}

/** The chosen one is softly tinted with a thin bright edge, as everywhere. */
function Choice({ on, onClick, children }: { on: boolean; onClick: () => void; children: ReactNode }) {
    return (
        <button
            type="button"
            aria-pressed={on}
            onClick={onClick}
            className={cn(
                'focus-inset relative min-w-0 rounded-lg border p-1.5 text-left transition-[border-color,background-color] duration-[120ms]',
                on ? 'border-accent-fg bg-accent-muted' : 'border-line bg-subtle hover:border-line-strong',
            )}
        >
            {children}
        </button>
    );
}

function Name({ on, children }: { on: boolean; children: ReactNode }) {
    return (
        <span className="flex min-h-7 items-center gap-1.5 px-1 pt-1.5">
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
    onClick,
}: {
    on: boolean;
    theme: Theme;
    own?: boolean;
    badge?: boolean;
    onClick: () => void;
}) {
    const When = theme.base === 'dark' ? Moon : Sun;
    return (
        <Choice on={on} onClick={onClick}>
            <ThemePicture theme={theme} own={own} />
            <Name on={on}>
                <When size={14} aria-hidden="true" className="shrink-0 text-fg-muted" />
                <span className="-my-1 truncate py-1">{theme.name}</span>
                <span className="sr-only">, {theme.base}</span>
            </Name>
            {badge && (
                // On the picture, so that the name keeps its room on a phone.
                <span className="absolute top-3 right-3 flex rounded-full bg-panel">
                    <ChoiceBadge mark="suggested" />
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
                    style={{ background: colour }}
                    className={cn(
                        'tap-compact ui-press grid size-[26px] place-items-center pointer-coarse:size-8 max-sm:size-9 rounded-full ring-offset-2 ring-offset-panel',
                        value === colour && 'ring-2 ring-fg-2',
                    )}
                >
                    {value === colour && <Check size={16} aria-hidden="true" className="text-[#0b0d10]" />}
                </button>
            ))}
        </div>
    );
}

function Accent({ theme }: { theme: Theme }) {
    const name = readyAccents.find((one) => one.colour === theme.accent)?.name ?? 'Your colour';
    return (
        <Card as="section" aria-labelledby="accent">
            <CardHeader id="accent" title="Accent" description={name} beside />
            <div className="grid grid-cols-1 gap-4 px-4 pt-1.5 pb-4 sm:grid-cols-[minmax(0,1fr)_minmax(0,10.5rem)]">
                <div className="flex min-w-0 flex-col gap-4">
                    <Accents value={theme.accent} />
                    <div className="sm:max-w-52">
                        <AccentField theme={theme} />
                    </div>
                </div>
                <Sample />
            </div>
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

function OwnTheme({ theme }: { theme: Theme }) {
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
                title="Your own theme"
                description={<span className="nums">Text contrast {formatNumber(text, 1)}:1</span>}
                beside
            />
            <div className="flex flex-col gap-4 px-4 pt-1.5 pb-4">
                <Field label="Name" error={isThemeName(name) ? undefined : 'Use 1 to 40 letters, numbers and spaces.'}>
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
                                if (isThemeName(event.target.value)) {
                                    setShown(event.target.value);
                                    editTheme({ name: event.target.value }, 'name');
                                }
                            }}
                        />
                    )}
                </Field>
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
            </div>
        </Card>
    );
}
