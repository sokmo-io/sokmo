import { cn } from '@/lib/cn';
import type { IconName } from '@/lib/status';

import * as G from './icons';
import type { GlyphComponent, GlyphProps } from './icons';

/*
 * Line icons for navigation, buttons, lists, empty states and status:
 * Sokmo's own 1.5px set (components/icons). Pages name them by IconName,
 * or pass a glyph component.
 */

export const lineIcons: Record<IconName, GlyphComponent> = {
    agent: G.Agent,
    alert: G.Alert,
    'arrow-left': G.ArrowLeft,
    audit: G.Diary,
    build: G.Hammer,
    backup: G.Backup,
    'badge-deploying': G.Loader,
    'badge-failed': G.CircleX,
    'badge-rolledback': G.Rollback,
    'badge-up': G.CircleCheck,
    bell: G.Bell,
    'bell-off': G.BellOff,
    bolt: G.Bolt,
    book: G.Book,
    bot: G.Bot,
    certificate: G.Certificate,
    clock: G.Clock,
    command: G.Command,
    cpu: G.Cpu,
    database: G.Database,
    deploy: G.Deploy,
    diary: G.Diary,
    disk: G.Disk,
    domain: G.Domain,
    env: G.Env,
    environment: G.Environment,
    filter: G.Filter,
    firewall: G.Firewall,
    folder: G.Folder,
    gauge: G.Gauge,
    'git-branch': G.GitBranch,
    github: G.GitHub,
    grid: G.Grid,
    health: G.Health,
    help: G.Help,
    history: G.History,
    home: G.Overview,
    https: G.Lock,
    layers: G.Layers,
    link: G.Link,
    logs: G.Logs,
    mcp: G.Mcp,
    memory: G.Memory,
    more: G.More,
    network: G.Network,
    overview: G.Overview,
    package: G.Package,
    palette: G.Palette,
    pause: G.Pause,
    pending: G.CircleDashed,
    php: G.Php,
    redis: G.Redis,
    price: G.Price,
    refresh: G.Refresh,
    release: G.Release,
    restart: G.Restart,
    rocket: G.Rocket,
    rollback: G.Rollback,
    scheduler: G.Scheduler,
    search: G.Search,
    security: G.Shield,
    server: G.Server,
    settings: G.Sliders,
    sidebar: G.Sidebar,
    site: G.Site,
    sokmo: G.Sokmo,
    sort: G.Sort,
    'ssh-key': G.Token,
    system: G.Bolt,
    team: G.Team,
    terminal: G.Terminal,
    token: G.Token,
    user: G.User,
    variables: G.Variables,
    warning: G.Warning,
    worker: G.Worker,
};

export type IconSource = IconName | GlyphComponent;

interface IconProps extends Omit<GlyphProps, 'name'> {
    name: IconSource;
}

/** A line icon by name (or a glyph component). Hidden from screen readers unless given a label. */
export function Icon({ name, size = 16, className, ...rest }: IconProps) {
    const Component = typeof name === 'string' ? lineIcons[name] : name;
    return <Component size={size} className={cn('shrink-0', className)} {...rest} />;
}
