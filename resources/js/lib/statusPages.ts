import type { Tone } from '@/lib/status';
import type { IncidentState, PublicState, StatusPageLook } from '@/types/models';

export const publicTone: Record<PublicState, Tone> = {
    operational: 'ok',
    degraded: 'warn',
    down: 'bad',
    no_data: 'neutral',
};

export const publicLabel: Record<PublicState, string> = {
    operational: 'Operational',
    degraded: 'Degraded',
    down: 'Down',
    no_data: 'No data',
};

export const incidentLabel: Record<IncidentState | 'ongoing', string> = {
    ongoing: 'Ongoing',
    investigating: 'Investigating',
    identified: 'Identified',
    monitoring: 'Monitoring',
    resolved: 'Resolved',
};

export const defaultLook: StatusPageLook = {
    layout: 'classic',
    theme: 'system',
    accent: null,
    intro: null,
    links: [],
    show_bars: true,
    show_uptime: true,
    show_past_incidents: true,
};

export const COLOUR = /^#[0-9a-f]{6}$/i;

export function isWebAddress(text: string): boolean {
    return /^https?:\/\//i.test(text.trim()) && URL.canParse(text.trim());
}
