import type { Tone } from '@/lib/status';
import type { IncidentState, PublicState, StatusPageLook, StatusSiteChoice, StatusSiteOption } from '@/types/models';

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

/** A page as its form holds it. */
export interface StatusPageFields {
    name: string;
    slug: string;
    indexable: boolean;
    /** Only on a page that exists. No name for a page without its own domain. */
    domain?: { name: string | null };
    sites: StatusSiteChoice[];
    look: StatusPageLook;
}

export function asChoice({ id, name }: StatusSiteOption): StatusSiteChoice {
    return { id, name, show_domain: false, group: null };
}

/** The most sites one page can list. */
export const MOST_SITES = 50;

export interface SiteSection {
    id: string;
    name: string;
    sites: StatusSiteOption[];
}

export type Sections = 'project' | 'server';

/** The sites under their projects or servers, by name, with 2 before 10. */
export function sectionsBy(by: Sections, sites: StatusSiteOption[]): SiteSection[] {
    const sections = new Map<string, SiteSection>();
    for (const site of sites) {
        const [id, name] = by === 'project' ? [site.project_id, site.project] : [site.server_id, site.server];
        const section = sections.get(id) ?? { id, name, sites: [] };
        section.sites.push(site);
        sections.set(id, section);
    }
    return [...sections.values()].sort((one, other) =>
        one.name.localeCompare(other.name, undefined, { numeric: true }),
    );
}

/** Projects, or servers for a team that keeps everything in one project. */
export function usualSections(sites: StatusSiteOption[]): Sections {
    return new Set(sites.map((site) => site.project_id)).size > 1 ? 'project' : 'server';
}
