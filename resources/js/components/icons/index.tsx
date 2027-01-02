import { SiGithub } from '@icons-pack/react-simple-icons';
import type { GlyphComponent } from './glyph';
import { glyph } from './glyph';
import { SOKMO_MARK } from './sokmoMark';

export { glyph, type GlyphComponent, type GlyphProps, type IconSize } from './glyph';

const tint = { fill: 'currentColor', fillOpacity: 0.18 };
const ink = { fill: 'currentColor', stroke: 'none' };
const dial = <circle cx="8" cy="8" r="6.5" {...tint} />;

// Navigation
export const Overview = glyph(
    'Overview',
    <>
        <rect x="1.5" y="1.5" width="5" height="5" rx="1.25" {...tint} />
        <rect x="9.5" y="1.5" width="5" height="5" rx="1.25" {...tint} />
        <rect x="1.5" y="9.5" width="5" height="5" rx="1.25" {...tint} />
        <rect x="9.5" y="9.5" width="5" height="5" rx="1.25" fill="currentColor" />
    </>,
);
export const Home = Overview;
export const Grid = Overview;

export const Site = glyph(
    'Site',
    <>
        <rect x="1.5" y="2.5" width="13" height="11" rx="2" {...tint} />
        <path d="M1.5 6.5h13M5.5 6.5v7" />
        <path d="M4 4.5h1" strokeWidth="1.25" />
    </>,
);

export const Folder = glyph(
    'Folder',
    <path d="M1.5 4.5a2 2 0 0 1 2-2h2.75l2 2h4.25a2 2 0 0 1 2 2v5a2 2 0 0 1-2 2h-9a2 2 0 0 1-2-2z" {...tint} />,
);

export const Server = glyph(
    'Server',
    <>
        <rect x="1.5" y="1.5" width="13" height="5" rx="1.5" {...tint} />
        <rect x="1.5" y="9.5" width="13" height="5" rx="1.5" {...tint} />
        <path d="M4 4h.25M4 12h.25M9 4h3M9 12h3" />
    </>,
);

export const Layers = glyph(
    'Layers',
    <>
        <path d="M8 1.75 14.25 5 8 8.25 1.75 5z" {...tint} />
        <path d="M1.75 8 8 11.25 14.25 8M1.75 11 8 14.25 14.25 11" />
    </>,
);

export const Deploy = glyph(
    'Deploy',
    <>
        <path d="M4.5 8.5C7 4 10 1.5 14.5 1.5c0 4.5-2.5 7.5-7 10z" {...tint} />
        <path d="M6.5 5.5H4L1.5 8l3 .5M10.5 9.5V12L8 14.5l-.5-3M4.5 11.5l-2.5 2.5" />
        <circle cx="10.5" cy="5.5" r="1.25" {...ink} />
    </>,
);
export const Rocket = Deploy;

export const Diary = glyph(
    'Diary',
    <>
        <path
            d="M8 4C6 2.5 4 2.5 1.5 2.5v10c2.5 0 4.5 0 6.5 1.5 2-1.5 4-1.5 6.5-1.5v-10C12 2.5 10 2.5 8 4Z"
            {...tint}
        />
        <path d="M8 4v10M4 6l1.5.25M10.5 6.25 12 6" />
    </>,
);
export const Book = Diary;

/** An AI client. What Sokmo does itself, its agent on a server too, has the mark of Sokmo. */
export const Agent = glyph(
    'Agent',
    <>
        <rect x="2.5" y="5" width="11" height="9" rx="2.5" {...tint} />
        <path d="M8 5V2M6.5 2h3M5.75 9v1M10.25 9v1M1 8.5v2M15 8.5v2" />
    </>,
);
export const Bot = Agent;
/** The mark of Sokmo in the ink of the line icons. Beside other logos, use Logo. */
export const Sokmo = glyph(
    'Sokmo',
    <g transform="translate(1 1) scale(.29167)" {...ink}>
        {SOKMO_MARK.map((d) => (
            <path key={d} d={d} />
        ))}
    </g>,
);

export const Sliders = glyph(
    'Sliders',
    <>
        <path d="M1.5 4.5H8m4 0h2.5m-13 7H4m4 0h6.5" />
        <circle cx="10" cy="4.5" r="2" {...tint} />
        <circle cx="6" cy="11.5" r="2" {...tint} />
    </>,
);

export const Cog = glyph(
    'Cog',
    <>
        <path
            d="M6.5 1.5h3L10 3l1 .6 1.6-.3 1.5 2.6L13 7.1v1.8l1.1 1.2-1.5 2.6-1.6-.3-1 .6-.5 1.5h-3L6 13l-1-.6-1.6.3-1.5-2.6L3 8.9V7.1L1.9 5.9l1.5-2.6 1.6.3 1-.6z"
            {...tint}
        />
        <circle cx="8" cy="8" r="2.25" />
    </>,
);
export const Settings = Cog;

export const Bell = glyph(
    'Bell',
    <>
        <path d="M2 11.5C5 8 1 2 8 2s3 6 6 9.5z" {...tint} />
        <path d="M6.5 14q1.5 1 3 0" />
    </>,
);

export const BellOff = glyph(
    'BellOff',
    <>
        <path d="M6.5 2.25Q7 2 8 2c5.5 0 4 4.5 4.75 7M4 4c-1 2 .25 5-2 7.5h9.5" {...tint} />
        <path d="M6.5 14q1.5 1 3 0M1.5 1.5l13 13" />
    </>,
);

export const User = glyph(
    'User',
    <>
        <circle cx="8" cy="4.5" r="3" {...tint} />
        <path d="M2.5 14c0-3 2.5-4.5 5.5-4.5s5.5 1.5 5.5 4.5z" {...tint} />
    </>,
);
export const Team = glyph(
    'Team',
    <>
        <circle cx="5.5" cy="5" r="2.75" {...tint} />
        <path d="M1 13.5C1 11 3 10 5.5 10S10 11 10 13.5z" {...tint} />
        <path d="M10.5 2.5a2.5 2.5 0 0 1 0 5M11.5 10q3 .5 3 3.5h-2" />
    </>,
);
export const Users = Team;

// Infrastructure
export const Worker = glyph(
    'Worker',
    <>
        <path d="M2 3h6M1 8h5M2 13h6" />
        <path d="M9 4.5v7L14.5 8z" {...tint} />
    </>,
);

export const Scheduler = glyph(
    'Scheduler',
    <>
        <path d="M1.5 5.5h13v-1a2 2 0 0 0-2-2h-9a2 2 0 0 0-2 2z" {...tint} />
        <path d="M1.5 5.5v6a2 2 0 0 0 2 2h2.25M5 1v2.75M11 1v2.75" />
        <circle cx="4.5" cy="8.25" r=".8" {...ink} />
        <circle cx="4.5" cy="10.75" r=".8" {...ink} />
        <circle cx="11.25" cy="11.25" r="3.25" {...tint} />
        <path d="M11.25 9.75v1.6l1 .65" strokeWidth="1.25" />
    </>,
);

export const Token = glyph(
    'Token',
    <>
        <circle cx="5" cy="11" r="3.5" {...tint} />
        <path d="m7.5 8.5 7-7M12 4l2 2M9.5 6.5 11 8" />
    </>,
);
export const Trash = glyph(
    'Trash',
    <>
        <path d="M3.5 4.5h9l-.6 8.1a2 2 0 0 1-2 1.9H6.1a2 2 0 0 1-2-1.9z" {...tint} />
        <path d="M1.5 4.5h13M5.5 4.5V3a1.5 1.5 0 0 1 1.5-1.5h2A1.5 1.5 0 0 1 10.5 3v1.5M6.75 7.5v4M9.25 7.5v4" />
    </>,
);

export const Pencil = glyph(
    'Pencil',
    <>
        <path d="M10.75 2.25a1.77 1.77 0 0 1 2.5 0l.5.5a1.77 1.77 0 0 1 0 2.5L5.5 13.5l-4 1 1-4z" {...tint} />
        <path d="m9 4 3 3" />
    </>,
);

export const Key = Token;
export const KeyRound = Token;

export const GitHub: GlyphComponent = ({ size = 16, className }) => (
    <SiGithub size={size} className={className} aria-hidden="true" focusable="false" />
);
export const Cloud = glyph(
    'Cloud',
    <path d="M4.5 13a3.5 3.5 0 0 1-.55-6.96 4.6 4.6 0 0 1 8.93 1.22A2.9 2.9 0 0 1 12 13Z" {...tint} />,
);
export const Git = GitHub;
export const GitBranch = glyph(
    'GitBranch',
    <>
        <path d="M4 5.5v5M12 7c0 4-4.5 3-6.5 5" />
        <circle cx="4" cy="3.5" r="2" {...tint} />
        <circle cx="4" cy="12.5" r="2" {...tint} />
        <circle cx="12" cy="5" r="2" {...tint} />
    </>,
);
export const Mcp = glyph(
    'Mcp',
    <>
        <path d="M5 4 3.5 5.5a5 5 0 0 0 7 7L12 11Z" {...tint} />
        <path d="M6.5 5.5l4-4m0 8 4-4M4 12l-2.5 2.5M4.5 3.5l8 8" />
    </>,
);

export const Link = glyph(
    'Link',
    <path d="m6.5 9.5 3-3M7.2 4.6l1.1-1.1a2.75 2.75 0 0 1 3.9 3.9l-1.1 1.1m-2.3 2.9-1.1 1.1a2.75 2.75 0 0 1-3.9-3.9l1.1-1.1" />,
);

export const Database = glyph(
    'Database',
    <>
        <path d="M2.5 4v8c0 3.3 11 3.3 11 0V4" {...tint} />
        <ellipse cx="8" cy="4" rx="5.5" ry="2.25" {...tint} />
        <path d="M2.5 8c0 3 11 3 11 0" />
    </>,
);
export const Backup = glyph(
    'Backup',
    <>
        <ellipse cx="7" cy="4" rx="5" ry="2.25" {...tint} />
        <path d="M2 4v7c0 1.5 2 2.5 5 2.5M12 4v2M2 7.5c0 1.25 2 2.25 5 2.25" />
        <path d="M12 8.5v6M9.5 12l2.5 2.5 2.5-2.5" />
    </>,
);
export const Globe = glyph(
    'Globe',
    <>
        {dial}
        <path d="M1.5 8h13M8 1.5c3.5 3.5 3.5 9.5 0 13-3.5-3.5-3.5-9.5 0-13Z" />
    </>,
);
export const Domain = Globe;

export const Certificate = glyph(
    'Certificate',
    <>
        <path d="M7 12.5H3a1.5 1.5 0 0 1-1.5-1.5V4A1.5 1.5 0 0 1 3 2.5h10A1.5 1.5 0 0 1 14.5 4v2" {...tint} />
        <path d="M4.5 5.5h6M4.5 8.5H7M10 11.5v3l2-1 2 1v-3" />
        <circle cx="12" cy="10" r="2.5" {...tint} />
    </>,
);
export const Lock = glyph(
    'Lock',
    <>
        <rect x="2.5" y="6.5" width="11" height="8" rx="2" {...tint} />
        <path d="M5 6.5v-2a3 3 0 0 1 6 0v2M8 9.5v2" />
    </>,
);

export const Shield = glyph(
    'Shield',
    <>
        <path d="M8 1.5 14 4v3q0 5-6 7.5Q2 12 2 7V4Z" {...tint} />
        <path d="m5.5 7.5 1.75 1.75 3.5-3.5" />
    </>,
);
export const ShieldX = glyph(
    'ShieldX',
    <>
        <path d="M8 1.5 14 4v3q0 5-6 7.5Q2 12 2 7V4Z" {...tint} />
        <path d="m6 5.75 4 4m0-4-4 4" />
    </>,
);
export const Firewall = glyph(
    'Firewall',
    <>
        <rect x="1.5" y="2.5" width="13" height="11" rx="1.5" {...tint} />
        <path d="M1.5 6h13m-13 4h13M6 2.5V6m4 0v4m-4 0v3.5" />
    </>,
);
export const Env = glyph(
    'Env',
    <>
        <path d="M5 2H4a1 1 0 0 0-1 1v3q0 2-1.75 2Q3 8 3 10v3a1 1 0 0 0 1 1h1M11 2h1a1 1 0 0 1 1 1v3q0 2 1.75 2Q13 8 13 10v3a1 1 0 0 1-1 1h-1" />
        <path d="M6 6.5h4M6 9.5h4" />
    </>,
);
export const Variables = Env;
export const Environment = Env;
export const Logs = glyph(
    'Logs',
    <>
        <path d="M6 3h8M6 8h6m-6 5h8" />
        <g {...ink}>
            <circle cx="2.5" cy="3" r="1.25" />
            <circle cx="2.5" cy="8" r="1.25" />
            <circle cx="2.5" cy="13" r="1.25" />
        </g>
    </>,
);
export const Terminal = glyph(
    'Terminal',
    <>
        <rect x="1.5" y="2" width="13" height="12" rx="2" {...tint} />
        <path d="m4.5 5.5 2.5 2.5-2.5 2.5M9 10.5h2.5" />
    </>,
);

export const Cpu = glyph(
    'Cpu',
    <>
        <rect x="3" y="3" width="10" height="10" rx="2" {...tint} />
        <path d="M6 1v2m4-2v2M6 13v2m4-2v2M1 6h2m-2 4h2m10-4h2m-2 4h2" />
        <rect x="6" y="6" width="4" height="4" rx=".75" {...ink} />
    </>,
);
export const Memory = glyph(
    'Memory',
    <>
        <rect x="1.5" y="3" width="13" height="8" rx="1.5" {...tint} />
        <path d="M5 6v2M8 6v2m3-2v2M3.5 11v2m3-2v2m3-2v2m3-2v2" />
    </>,
);
export const Gauge = glyph(
    'Gauge',
    <>
        <path d="M2.6 12.5a6.25 6.25 0 1 1 10.8 0z" {...tint} />
        <path d="m8 9.5 2.5-3.25" />
        <circle cx="8" cy="9.5" r="1" {...ink} />
    </>,
);
export const Disk = glyph(
    'Disk',
    <>
        <path d="m1.5 10 2-6A2 2 0 0 1 5.5 2.5h5a2 2 0 0 1 2 1.5l2 6" {...tint} />
        <rect x="1.5" y="8.5" width="13" height="5" rx="1.5" {...tint} />
        <path d="M4 11h.25M10 11h2" />
    </>,
);
export const Network = glyph(
    'Network',
    <>
        <rect x="5.5" y="1.5" width="5" height="4" rx="1" {...tint} />
        <rect x="1.5" y="10.5" width="5" height="4" rx="1" {...tint} />
        <rect x="9.5" y="10.5" width="5" height="4" rx="1" {...tint} />
        <path d="M8 5.5V8m-4 2.5V8h8v2.5" />
    </>,
);

// Notifications
export const Webhook = glyph(
    'Webhook',
    <>
        <path d="M10.5 4a2.5 2.5 0 1 0-3.75 2.16L4 11.5M2 10a2.5 2.5 0 1 0 4.5 1.5H12m-2 1.5a2.5 2.5 0 1 0 1-3.8L8 4" />
    </>,
);
export const Mail = glyph(
    'Mail',
    <>
        <rect x="1.5" y="3" width="13" height="10" rx="1.75" {...tint} />
        <path d="m2 4 6 5 6-5" />
    </>,
);
export const MessageSquare = glyph(
    'MessageSquare',
    <>
        <path d="M2 14V4a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2v5a2 2 0 0 1-2 2H6z" {...tint} />
        <path d="M5 6.5h6" />
    </>,
);
export const Send = glyph(
    'Send',
    <>
        <path d="m1.5 6.5 13-5-5 13-2.5-5.5z" {...tint} />
        <path d="m7 9 7.5-7.5" />
    </>,
);
export const Hash = glyph('Hash', <path d="M2.5 6h12M1.5 10h12M7 2 5 14M11 2 9 14" />);

// Status
export const CircleCheck = glyph(
    'CircleCheck',
    <>
        {dial}
        <path d="m5 8 2 2 4-4.25" />
    </>,
);
export const CircleX = glyph(
    'CircleX',
    <>
        {dial}
        <path d="m6 6 4 4m0-4-4 4" />
    </>,
);
export const CircleDashed = glyph('CircleDashed', <circle cx="8" cy="8" r="6.5" strokeDasharray="2.1 3" {...tint} />);
export const Alert = glyph(
    'Alert',
    <>
        <path d="M7 2.75a1.15 1.15 0 0 1 2 0l5.5 9.5A1.2 1.2 0 0 1 13.5 14h-11a1.2 1.2 0 0 1-1-1.75z" {...tint} />
        <path d="M8 6v2.75" />
        <circle cx="8" cy="11.5" r=".9" {...ink} />
    </>,
);
export const Warning = Alert;
export const Info = glyph(
    'Info',
    <>
        {dial}
        <circle cx="8" cy="5" r="1" {...ink} />
        <path d="M7 8h1v3h1" />
    </>,
);
export const Help = glyph(
    'Help',
    <>
        {dial}
        <path d="M6 6a2 2 0 1 1 3 1.75Q8 8.25 8 9" />
        <circle cx="8" cy="11.5" r=".9" {...ink} />
    </>,
);
export const Pulse = glyph('Pulse', <path d="M1 8h3.5l2-6 3 12 2-6H15" />);
export const Activity = Pulse;
export const Health = Pulse;
export const Bolt = glyph('Bolt', <path d="M9.5 1.5 3 9h4.5l-1 5.5L13 7H8.5Z" {...tint} />);
export const Loader = glyph(
    'Loader',
    <>
        <circle cx="8" cy="8" r="6.25" strokeOpacity=".2" />
        <path d="M8 1.75A6.25 6.25 0 0 1 14.25 8" />
    </>,
);
export const Price = glyph(
    'Price',
    <>
        {dial}
        <path d="M10 5.75C9.6 5.1 8.9 4.75 8 4.75c-1.2 0-2 .6-2 1.55C6 8.5 10 7.4 10 9.7c0 .95-.8 1.55-2 1.55-.9 0-1.6-.35-2-1M8 3.5v9" />
    </>,
);
export const Clock = glyph(
    'Clock',
    <>
        {dial}
        <path d="M8 4.5V8l2.5 1.5" />
    </>,
);
export const History = glyph(
    'History',
    <>
        <path d="M2 5.5a6.25 6.25 0 1 1-.25 4" />
        <path d="M1.5 2v4h4M8 5v3l2 1.5" />
    </>,
);

// Controls
export const Rollback = glyph('Rollback', <path d="m5.5 2-4 4 4 4m-4-4h9a3.75 3.75 0 0 1 0 7.5H7" />);
export const Restart = glyph('Restart', <path d="M14 8a6 6 0 1 1-1.5-4L14 5.5M14 1.5v4h-4" />);
export const Refresh = glyph(
    'Refresh',
    <path d="M2 6a6.25 6.25 0 0 1 10-2.5L14 5.5m0-4v4h-4M14 10a6.25 6.25 0 0 1-10 2.5l-2-2m0 4v-4h4" />,
);
export const Play = glyph('Play', <path d="M4 2.5v11L13 8z" {...tint} />);
export const Pause = glyph(
    'Pause',
    <>
        <rect x="3" y="2.5" width="3" height="11" rx="1" {...tint} />
        <rect x="10" y="2.5" width="3" height="11" rx="1" {...tint} />
    </>,
);
/** A cube: a release, and the page of deployments. */
export const Release = glyph(
    'Release',
    <>
        <path d="M8 1.75 14 5v6l-6 3.25L2 11V5Z" {...tint} />
        <path d="m2 5 6 3.25L14 5M8 8.25v6" />
    </>,
);
/** A piece that is added: a package of Composer, npm or Ubuntu, or an extension of PHP. */
export const Package = glyph(
    'Package',
    <path d="M2 5h3.25v-.75a1.75 1.75 0 0 1 3.5 0V5H12v3h.5a1.75 1.75 0 0 1 0 3.5H12V14H2z" {...tint} />,
);
export const Hammer = glyph(
    'Hammer',
    <>
        <path d="M2 7.5 7.5 2 10 4.5 4.5 10z" {...tint} />
        <path d="M7.25 7.25 14 14" />
    </>,
);
export const Stop = glyph('Stop', <rect x="3" y="3" width="10" height="10" rx="1.5" {...tint} />);
/** The logo of PHP. It is 20 wide in a box of 16, or its letters are too small to read. */
export const Php = glyph(
    'Php',
    <path
        transform="translate(-2 -2) scale(.8333)"
        d="M7.01 10.207h-.944l-.515 2.648h.838c.556 0 .97-.105 1.242-.314.272-.21.455-.559.55-1.049.092-.47.05-.802-.124-.995-.175-.193-.523-.29-1.047-.29zM12 5.688C5.373 5.688 0 8.514 0 12s5.373 6.313 12 6.313S24 15.486 24 12c0-3.486-5.373-6.312-12-6.312zm-3.26 7.451c-.261.25-.575.438-.917.551-.336.108-.765.164-1.285.164H5.357l-.327 1.681H3.652l1.23-6.326h2.65c.797 0 1.378.209 1.744.628.366.418.476 1.002.33 1.752a2.836 2.836 0 0 1-.305.847c-.143.255-.33.49-.561.703zm4.024.715l.543-2.799c.063-.318.039-.536-.068-.651-.107-.116-.336-.174-.687-.174H11.46l-.704 3.625H9.388l1.23-6.327h1.367l-.327 1.682h1.218c.767 0 1.295.134 1.586.401s.378.7.263 1.299l-.572 2.944h-1.389zm7.597-2.265a2.782 2.782 0 0 1-.305.847c-.143.255-.33.49-.561.703a2.44 2.44 0 0 1-.917.551c-.336.108-.765.164-1.286.164h-1.18l-.327 1.682h-1.378l1.23-6.326h2.649c.797 0 1.378.209 1.744.628.366.417.477 1.001.331 1.751zM17.766 10.207h-.943l-.516 2.648h.838c.557 0 .971-.105 1.242-.314.272-.21.455-.559.551-1.049.092-.47.049-.802-.125-.995s-.524-.29-1.047-.29z"
        {...ink}
    />,
    { wide: true },
);
/** The logo of Redis. */
export const Redis = glyph(
    'Redis',
    <path
        transform="scale(.6667)"
        d="M22.71 13.145c-1.66 2.092-3.452 4.483-7.038 4.483-3.203 0-4.397-2.825-4.48-5.12.701 1.484 2.073 2.685 4.214 2.63 4.117-.133 6.94-3.852 6.94-7.239 0-4.05-3.022-6.972-8.268-6.972-3.752 0-8.4 1.428-11.455 3.685C2.59 6.937 3.885 9.958 4.35 9.626c2.648-1.904 4.748-3.13 6.784-3.744C8.12 9.244.886 17.05 0 18.425c.1 1.261 1.66 4.648 2.424 4.648.232 0 .431-.133.664-.365a100.49 100.49 0 0 0 5.54-6.765c.222 3.104 1.748 6.898 6.014 6.898 3.819 0 7.604-2.756 9.33-8.965.2-.764-.73-1.361-1.261-.73zm-4.349-5.013c0 1.959-1.926 2.922-3.685 2.922-.941 0-1.664-.247-2.235-.568 1.051-1.592 2.092-3.225 3.21-4.973 1.972.334 2.71 1.43 2.71 2.619z"
        {...ink}
    />,
);
export const Plus = glyph('Plus', <path d="M8 2.5v11M2.5 8h11" />);
/** Waits: nothing happened yet. */
export const Ring = glyph('Ring', <circle cx="8" cy="8" r="5" />);
export const NotEqual = glyph('NotEqual', <path d="M3 6h10M3 10h10M10.5 2.5l-5 11" />);
export const Minus = glyph('Minus', <path d="M2.5 8h11" />);
export const X = glyph('X', <path d="m3.5 3.5 9 9m0-9-9 9" />);
export const Check = glyph('Check', <path d="m2 8 4 4 8-8.5" />);
export const Search = glyph(
    'Search',
    <>
        <circle cx="7" cy="7" r="5.25" {...tint} />
        <path d="m11 11 3.5 3.5" />
    </>,
);
export const Command = glyph(
    'Command',
    <path d="M6 6H4a2 2 0 1 1 2-2v8a2 2 0 1 1-2-2h8a2 2 0 1 1-2 2V4a2 2 0 1 1 2 2Z" />,
);
export const Filter = glyph('Filter', <path d="M1.5 2.5h13v1.75l-5 5V13l-3 1V9.25l-5-5Z" {...tint} />);
export const Sort = glyph('Sort', <path d="M5 13.5v-11m-3 3 3-3 3 3m3-3v11m-3-3 3 3 3-3" />);

export const Fingerprint = glyph(
    'Fingerprint',
    <>
        <path d="M2.6 4.4a6.4 6.4 0 0 1 10.8 0" />
        <path d="M3 11.4c.3-1 .5-2 .5-3.1V7.6a4.5 4.5 0 0 1 9 0v.9c0 1.2-.1 2.4-.4 3.5" />
        <path d="M5.2 13.4c.4-1.4.6-2.9.6-4.4V7.6a2.2 2.2 0 0 1 4.4 0v1.2c0 1.8-.2 3.6-.7 5.2" />
        <path d="M8 7.6v1.2c0 2-.3 3.9-.9 5.7" />
    </>,
);
/** A phone that shows a code. */
export const PhoneCode = glyph(
    'PhoneCode',
    <>
        <rect x="3.5" y="1.5" width="9" height="13" rx="2" {...tint} />
        <path d="M5.9 6h.01M8 6h.01M10.1 6h.01M5.9 9h.01M8 9h.01M10.1 9h.01" strokeWidth="1.8" />
        <path d="M7 12.2h2" />
    </>,
);
/** A field with a hidden word. */
export const PasswordField = glyph(
    'PasswordField',
    <>
        <rect x="1.5" y="4" width="13" height="8" rx="2" {...tint} />
        <path d="M4.8 8h.01M8 8h.01M11.2 8h.01" strokeWidth="2.2" />
    </>,
);
export const Eye = glyph(
    'Eye',
    <>
        <path d="M1 8s2.5-5 7-5 7 5 7 5-2.5 5-7 5-7-5-7-5Z" />
        <circle cx="8" cy="8" r="2" />
    </>,
);
export const EyeOff = glyph(
    'EyeOff',
    <>
        <path d="M1 8s2.5-5 7-5 7 5 7 5-2.5 5-7 5-7-5-7-5Z" />
        <circle cx="8" cy="8" r="2" />
        <path d="M2.5 13.5 13.5 2.5" />
    </>,
);

export const Copy = glyph(
    'Copy',
    <>
        <rect x="5.5" y="5.5" width="9" height="9" rx="1.75" {...tint} />
        <path d="M10.5 3A1.5 1.5 0 0 0 9 1.5H3A1.5 1.5 0 0 0 1.5 3v6A1.5 1.5 0 0 0 3 10.5" />
    </>,
);
export const Clipboard = glyph(
    'Clipboard',
    <>
        <path
            d="M5 3H4a1.5 1.5 0 0 0-1.5 1.5V13A1.5 1.5 0 0 0 4 14.5h8a1.5 1.5 0 0 0 1.5-1.5V4.5A1.5 1.5 0 0 0 12 3h-1"
            {...tint}
        />
        <rect x="5" y="1.5" width="6" height="3" rx="1" />
    </>,
);
export const ExternalLink = glyph(
    'ExternalLink',
    <path d="M9 2h5v5m0-5L7.5 8.5M12 10v2.5A1.5 1.5 0 0 1 10.5 14h-7A1.5 1.5 0 0 1 2 12.5v-7A1.5 1.5 0 0 1 3.5 4H6" />,
);
export const Download = glyph(
    'Download',
    <path d="M8 1.5v9m-3.5-3.5L8 10.5 11.5 7M2 10.5v2A1.5 1.5 0 0 0 3.5 14h9a1.5 1.5 0 0 0 1.5-1.5v-2" />,
);
export const Upload = glyph(
    'Upload',
    <path d="M8 10.5v-9M4.5 5 8 1.5 11.5 5M2 10.5v2A1.5 1.5 0 0 0 3.5 14h9a1.5 1.5 0 0 0 1.5-1.5v-2" />,
);
export const WrapText = glyph('WrapText', <path d="M1.5 3.5h13m-13 4H12a2.5 2.5 0 1 1 0 5H8m2-2-2 2 2 2m-8.5-2H5" />);
export const CornerDownLeft = glyph('CornerDownLeft', <path d="M14 2.5v5a2 2 0 0 1-2 2H2M6 5.5l-4 4 4 4" />);
export const LogOut = glyph(
    'LogOut',
    <>
        <path d="M6 2H3.5A1.5 1.5 0 0 0 2 3.5v9A1.5 1.5 0 0 0 3.5 14H6" {...tint} />
        <path d="M10.5 4.5 14 8l-3.5 3.5M14 8H6" />
    </>,
);
export const Menu = glyph('Menu', <path d="M2 3.5h12M2 8h12M2 12.5h12" />);
export const MoreHorizontal = glyph(
    'MoreHorizontal',
    <>
        <circle cx="3" cy="8" r="1.5" />
        <circle cx="8" cy="8" r="1.5" />
        <circle cx="13" cy="8" r="1.5" />
    </>,
    { fill: true },
);
export const Dots = MoreHorizontal;
export const More = MoreHorizontal;

const sidebar = (
    <>
        <rect x="1.5" y="2.5" width="13" height="11" rx="1.75" />
        <path d="M6 2.5v11H3a1.5 1.5 0 0 1-1.5-1.5V4A1.5 1.5 0 0 1 3 2.5Z" {...tint} />
    </>
);
export const PanelLeftClose = glyph(
    'PanelLeftClose',
    <>
        {sidebar}
        <path d="M11.5 6 9.5 8l2 2" />
    </>,
);
export const PanelLeftOpen = glyph(
    'PanelLeftOpen',
    <>
        {sidebar}
        <path d="m9.5 6 2 2-2 2" />
    </>,
);
export const Sidebar = glyph('Sidebar', sidebar);

export const ChevronDown = glyph('ChevronDown', <path d="m4 6 4 4 4-4" />);
export const ChevronUp = glyph('ChevronUp', <path d="m4 10 4-4 4 4" />);
export const ChevronRight = glyph('ChevronRight', <path d="m6 4 4 4-4 4" />);
export const ChevronLeft = glyph('ChevronLeft', <path d="m10 4-4 4 4 4" />);
export const ChevronsUpDown = glyph('ChevronsUpDown', <path d="m5 6 3-3 3 3m-6 4 3 3 3-3" />);
export const ArrowDown = glyph('ArrowDown', <path d="M8 2v12M3.5 9.5 8 14l4.5-4.5" />);
export const ArrowUp = glyph('ArrowUp', <path d="M8 14V2M3.5 6.5 8 2l4.5 4.5" />);
export const ArrowRight = glyph('ArrowRight', <path d="M2 8h12M9.5 3.5 14 8l-4.5 4.5" />);
export const ArrowLeft = glyph('ArrowLeft', <path d="M14 8H2m4.5-4.5L2 8l4.5 4.5" />);

export const Sun = glyph(
    'Sun',
    <>
        <circle cx="8" cy="8" r="3.25" {...tint} />
        <path d="M8 1v1.25M8 13.75V15M1 8h1.25M13.75 8H15M3 3l1 1m8 8 1 1M3 13l1-1m8-8 1-1" />
    </>,
);
export const Moon = glyph('Moon', <path d="M14 9.5A6.2 6.2 0 0 1 6.5 2 6.25 6.25 0 1 0 14 9.5Z" {...tint} />);
export const Monitor = glyph(
    'Monitor',
    <>
        <rect x="1.5" y="2" width="13" height="9" rx="1.75" {...tint} />
        <path d="M5 14h6M8 11v3" />
    </>,
);
export const Palette = glyph(
    'Palette',
    <>
        <path
            d="M8 1.5a6.5 6.5 0 0 0 0 13c1.1 0 1.6-.7 1.6-1.5 0-1-.8-1.3-.8-2.1 0-.8.6-1.4 1.5-1.4H12a2.5 2.5 0 0 0 2.5-2.4C14.5 4 11.6 1.5 8 1.5Z"
            {...tint}
        />
        <path d="M4.6 8.9h.01M5.4 5.5h.01M8.6 4.3h.01M11.4 6.2h.01" strokeWidth="2" />
    </>,
);
export const SunMoon = glyph(
    'SunMoon',
    <>
        {dial}
        <path d="M8 1.5v13a6.5 6.5 0 0 0 0-13Z" {...ink} />
    </>,
);

// What a PHP extension is for
export const Picture = glyph(
    'Picture',
    <>
        <rect x="1.5" y="2.5" width="13" height="11" rx="2" {...tint} />
        <circle cx="5.25" cy="6" r="1.1" {...ink} />
        <path d="m2.5 12 3.75-3.5 2.25 2 2.75-3 3 3" />
    </>,
);

export const Page = glyph(
    'Page',
    <>
        <path d="M3 3.5a2 2 0 0 1 2-2h4L13 5.5v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" {...tint} />
        <path d="M9 1.75V5.5h3.75M5.75 8.5h4.5M5.75 11h3" />
    </>,
);

export const Numbers = glyph(
    'Numbers',
    <>
        <rect x="2.5" y="1.5" width="11" height="13" rx="2" {...tint} />
        <path d="M5.25 4.75h5.5M5.5 8h.25M8 8h.25M10.5 8h.25M5.5 11h.25M8 11h.25M10.5 11h.25" />
    </>,
);

export const Exclaim = glyph('Exclaim', <path d="M8 3v6M8 12.75v.01" />);
