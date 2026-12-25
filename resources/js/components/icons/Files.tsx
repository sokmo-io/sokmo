import { useId, type ReactNode } from 'react';

import { cn } from '@/lib/cn';

/*
 * The kinds of files that visitors send, drawn for the card "Uploaded files". All are one family: the same
 * sheet, and on it one tile of the same size and place, in the colour of the kind and with one sign. The
 * colours are those of the theme. A gradient is found by its id, so each picture has ids of its own.
 */

const mix = (a: string, share: number, b: string) => `color-mix(in srgb, ${a} ${share}%, ${b})`;
const raised = 'var(--color-raised)';
const edge = 'var(--color-line-strong)';

const tones = {
    photo: 'text-info-fg',
    document: 'text-violet-fg',
    page: 'text-accent-fg',
    danger: 'text-danger-fg',
    unknown: 'text-fg-muted',
};

function Fade({ id, from, to }: { id: string; from: string; to: string }) {
    return (
        <linearGradient id={id} x2=".6" y2="1">
            <stop style={{ stopColor: from }} />
            <stop offset="1" style={{ stopColor: to }} />
        </linearGradient>
    );
}

const Sheet = ({ id, children }: { id: string; children: ReactNode }) => (
    <>
        <defs>
            <Fade id={`${id}-face`} from={mix(raised, 92, 'white')} to={raised} />
            <Fade id={`${id}-fold`} from={mix(edge, 80, 'white')} to={edge} />
            <clipPath id={`${id}-tile`}>
                <rect x="17" y="43" width="62" height="58" rx="10" />
            </clipPath>
        </defs>
        <path
            fill={`url(#${id}-face)`}
            className="stroke-line-strong"
            strokeWidth="4"
            d="M19 5H58Q62 5 65 8L86 29Q89 32 89 36V103Q89 115 77 115H19Q7 115 7 103V17Q7 5 19 5Z"
        />
        <path fill={`url(#${id}-fold)`} d="M60 5V22Q60 34 72 34H89Q89 32 86 29L65 8Q62 5 60 5Z" />
        {children}
    </>
);

/** The tile on the sheet. Its sign is drawn in `currentColor`. */
const Tile = ({ id, tone, children }: { id: string; tone: keyof typeof tones; children: ReactNode }) => (
    <g className={tones[tone]} clipPath={`url(#${id}-tile)`}>
        <path style={{ fill: mix('currentColor', 20, raised) }} d="M17 43H79V101H17Z" />
        {children}
    </g>
);

/** A sign of lines, all of one weight. */
const Sign = ({ d }: { d: string }) => <path stroke="currentColor" strokeWidth="7" d={d} />;

const Landscape = () => (
    <>
        <circle className="fill-cell-warn" cx="34" cy="60" r="7" />
        <path fill="currentColor" opacity=".5" d="M10 97L30 78Q34 74 38 78L62 101H10Z" />
        <path fill="currentColor" d="M22 104L54 70Q58 66 62 70L86 94V104Z" />
    </>
);

interface FileProps {
    /** In pixels. */
    height: number;
    className?: string;
}

function drawn(body: (id: string) => ReactNode, width = 96) {
    return function File({ height, className }: FileProps) {
        const id = `file${useId().replace(/\W/g, '')}`;
        return (
            <svg
                xmlns="http://www.w3.org/2000/svg"
                viewBox={`0 0 ${width} 120`}
                width={(height * width) / 120}
                height={height}
                fill="none"
                strokeLinecap="round"
                strokeLinejoin="round"
                aria-hidden="true"
                focusable="false"
                className={cn('shrink-0', className)}
            >
                {body(id)}
            </svg>
        );
    };
}

const kind = (tone: keyof typeof tones, sign: ReactNode) => (id: string) => (
    <Sheet id={id}>
        <Tile id={id} tone={tone}>
            {sign}
        </Tile>
    </Sheet>
);

const photo = kind('photo', <Landscape />);
const document = kind('document', <Sign d="M31 59H65M31 72H65M31 85H50" />);

/** A web page: the tile is the window of a browser. */
const page = kind(
    'page',
    <>
        <path fill="currentColor" d="M17 43H79V58H17Z" />
        <Sign d="M30 73H66M30 87H50" />
    </>,
);

export const PhotoFile = drawn(photo);

export const DocumentFile = drawn(document);

/** A vector drawing. */
export const DrawingFile = drawn(
    kind(
        'page',
        <>
            <circle cx="40" cy="65" r="12" fill="currentColor" />
            <rect x="44" y="70" width="23" height="21" rx="4" fill="currentColor" opacity=".5" />
        </>,
    ),
);

export const PageFile = drawn(page);

export const ScriptFile = drawn(kind('danger', <Sign d="M37 60L25 72L37 84M59 60L71 72L59 84M52 57L44 87" />));

export const SettingsFile = drawn(
    kind(
        'danger',
        <>
            <Sign d="M29 62H67M29 82H67" />
            <circle cx="56" cy="62" r="8" fill="currentColor" />
            <circle cx="40" cy="82" r="8" fill="currentColor" />
        </>,
    ),
);

/** Nobody knows what is in it. */
export const UnknownFile = drawn(
    kind('unknown', <Sign d="M38 63Q38 54 48 54Q58 54 58 63Q58 69 52 72Q48 74 48 78M48 90V90.1" />),
);

/** A photo, and the code that is in it. */
export const DisguisedFile = drawn((id) => (
    <>
        {photo(id)}
        <g className="text-danger-fg">
            <rect
                x="48"
                y="74"
                width="44"
                height="40"
                rx="12"
                fill="currentColor"
                style={{ stroke: raised }}
                strokeWidth="5"
            />
            <path className="stroke-panel" strokeWidth="6" d="M65 86L58 94L65 102M75 86L82 94L75 102" />
        </g>
    </>
));

export const FileStack = drawn(
    (id) => (
        <>
            <g transform="translate(44 64) rotate(-14) scale(.82) translate(-48 -60)">{document(`${id}a`)}</g>
            <g transform="translate(116 64) rotate(14) scale(.82) translate(-48 -60)">{page(`${id}b`)}</g>
            <g transform="translate(80 62) scale(.9) translate(-48 -60)">{photo(`${id}c`)}</g>
        </>
    ),
    160,
);
