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
    audit: G.Diary,
    backup: G.Backup,
    'badge-deploying': G.Loader,
    'badge-failed': G.CircleX,
    'badge-rolledback': G.Rollback,
    'badge-up': G.CircleCheck,
    bell: G.Bell,
    'bell-off': G.BellOff,
    bolt: G.Bolt,
    certificate: G.Certificate,
    clock: G.Clock,
    database: G.Database,
    deploy: G.Deploy,
    diary: G.Diary,
    domain: G.Domain,
    env: G.Env,
    firewall: G.Firewall,
    github: G.Git,
    health: G.Pulse,
    help: G.Help,
    history: G.History,
    home: G.Overview,
    https: G.Lock,
    logs: G.Logs,
    mcp: G.Mcp,
    overview: G.Overview,
    pending: G.CircleDashed,
    release: G.Release,
    restart: G.Restart,
    rollback: G.Rollback,
    scheduler: G.Scheduler,
    search: G.Search,
    server: G.Server,
    settings: G.Sliders,
    site: G.Site,
    'ssh-key': G.Token,
    system: G.Bolt,
    team: G.Team,
    terminal: G.Terminal,
    token: G.Token,
    user: G.User,
    worker: G.Worker,
};

export type IconSource = IconName | GlyphComponent;

interface IconProps extends Omit<GlyphProps, 'name'> {
    name: IconSource;
    size?: number;
}

/** A line icon by name (or a glyph component). Hidden from screen readers unless given a label. */
export function Icon({ name, size = 16, strokeWidth = 1.5, className, ...rest }: IconProps) {
    const Component = typeof name === 'string' ? lineIcons[name] : name;
    return <Component size={size} strokeWidth={strokeWidth} className={cn('shrink-0', className)} {...rest} />;
}
