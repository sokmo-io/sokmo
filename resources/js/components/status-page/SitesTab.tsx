import { useEffect, useMemo, useRef, useState } from 'react';

import { Button } from '@/components/Button';
import { Checkbox } from '@/components/Checkbox';
import { Field, TextInput, ValidationMessage } from '@/components/Field';
import { ArrowDown, ArrowUp, ChevronRight } from '@/components/icons';
import { cn } from '@/lib/cn';
import { plural } from '@/lib/format';
import { asChoice, MOST_SITES, sectionsBy, usualSections } from '@/lib/statusPages';
import type { StatusSiteChoice, StatusSiteOption } from '@/types/models';
import { Picker } from '@/components/Picker';

interface SitesTabProps {
    sites: StatusSiteChoice[];
    options: StatusSiteOption[];
    /** Sites that joined a project of the page after it was last saved. */
    fresh: StatusSiteOption[];
    errors: Record<string, string | undefined>;
    onChange: (sites: StatusSiteChoice[]) => void;
}

/** One line for each site, in the order visitors see. A site opens for its name, group and domain. */
export function SitesTab({ sites, options, fresh, errors, onChange }: SitesTabProps) {
    const [open, setOpen] = useState<string | null>(null);
    const [said, setSaid] = useState('');
    const list = useRef<HTMLUListElement>(null);
    const add = useRef<HTMLButtonElement>(null);
    const refocus = useRef<{ id: string; button: 'up' | 'down' } | null>(null);
    const groups = useMemo(() => [...new Set(sites.flatMap((site) => site.group?.trim() || []))], [sites]);
    const missing = (option: StatusSiteOption) => !sites.some((site) => site.id === option.id);
    const room = MOST_SITES - sites.length;
    const left = sectionsBy(usualSections(options), options.filter(missing));
    const joined = fresh.filter(missing);

    // Moving a row takes the focus off its button; at the end of the list the other button takes over.
    useEffect(() => {
        const wanted = refocus.current;
        if (!wanted) return;
        refocus.current = null;
        const row = list.current?.querySelector(`[data-site="${wanted.id}"]`);
        const button =
            row?.querySelector<HTMLButtonElement>(`[data-move="${wanted.button}"]:not(:disabled)`) ??
            row?.querySelector<HTMLButtonElement>('[data-move]:not(:disabled)');
        button?.focus();
    }, [sites]);

    function edit(id: string, changes: Partial<StatusSiteChoice>) {
        onChange(sites.map((site) => (site.id === id ? { ...site, ...changes } : site)));
    }

    function move(index: number, by: -1 | 1) {
        const next = [...sites];
        const [site] = next.splice(index, 1);
        next.splice(index + by, 0, site);
        refocus.current = { id: site.id, button: by < 0 ? 'up' : 'down' };
        setSaid(`${site.name} is now number ${index + by + 1} of ${sites.length}.`);
        onChange(next);
    }

    function addAll(added: StatusSiteOption[], what: string) {
        setSaid(`Added ${what}.`);
        onChange([...sites, ...added.map(asChoice)]);
    }

    return (
        <div className="flex flex-col gap-3">
            {joined.length > 0 && joined.length <= room && (
                <div className="flex items-center gap-3 rounded-md border border-accent-line bg-accent-muted px-3 py-2.5 text-[12.5px]">
                    <p className="min-w-0 flex-1 [overflow-wrap:anywhere] text-fg-2">
                        New since the last save:{' '}
                        <span className="font-medium text-fg">{joined.map((site) => site.name).join(', ')}</span>
                    </p>
                    <Button size="sm" variant="default" onClick={() => addAll(joined, plural(joined.length, 'site'))}>
                        Add<span className="sr-only"> the new sites</span>
                    </Button>
                </div>
            )}
            <datalist id="site-groups">
                {groups.map((group) => (
                    <option key={group} value={group} />
                ))}
            </datalist>
            {sites.length > 0 && (
                <ul ref={list} className="divide-y divide-line-muted rounded-md border border-line">
                    {sites.map((site, index) => {
                        const domain = options.find((option) => option.id === site.id)?.domain;
                        const name = site.name || domain;
                        const problem = errors[`sites.${index}.name`];
                        const shown = open === site.id || Boolean(problem);
                        return (
                            <li key={site.id} data-site={site.id}>
                                <div className="flex items-center gap-0.5 pr-1">
                                    <button
                                        type="button"
                                        aria-expanded={shown}
                                        aria-controls={`settings-${site.id}`}
                                        onClick={() => setOpen(shown ? null : site.id)}
                                        className="flex min-h-11 min-w-0 flex-1 items-center gap-2 rounded-md px-2.5 py-1.5 text-left transition-colors duration-[120ms] focus-inset hover:bg-hover"
                                    >
                                        <ChevronRight
                                            size={14}
                                            aria-hidden="true"
                                            className={cn('ui-chevron shrink-0 text-fg-2', shown && 'rotate-90')}
                                        />
                                        <span className="flex min-w-0 flex-col">
                                            <span className="truncate text-[12.5px] font-medium text-fg">{name}</span>
                                            {site.group?.trim() && (
                                                <span className="truncate text-[11.5px] text-fg-muted">
                                                    {site.group}
                                                </span>
                                            )}
                                        </span>
                                    </button>
                                    {sites.length > 1 &&
                                        (['up', 'down'] as const).map((way) => (
                                            <Button
                                                key={way}
                                                size="sm"
                                                variant="invisible"
                                                icon={way === 'up' ? ArrowUp : ArrowDown}
                                                data-move={way}
                                                disabled={index === (way === 'up' ? 0 : sites.length - 1)}
                                                onClick={() => move(index, way === 'up' ? -1 : 1)}
                                                className="px-1.5! max-sm:w-11!"
                                            >
                                                <span className="sr-only">
                                                    Move {name} {way}
                                                </span>
                                            </Button>
                                        ))}
                                </div>
                                <div
                                    id={`settings-${site.id}`}
                                    hidden={!shown}
                                    className="flex flex-col gap-3.5 border-t border-line-muted bg-sunken px-3 py-3"
                                >
                                    <Field label="Public name" error={problem}>
                                        {({ id, describedBy, invalid }) => (
                                            <TextInput
                                                id={id}
                                                data-name
                                                value={site.name}
                                                maxLength={60}
                                                autoComplete="off"
                                                aria-invalid={invalid}
                                                aria-describedby={describedBy}
                                                onChange={(event) => edit(site.id, { name: event.target.value })}
                                            />
                                        )}
                                    </Field>
                                    <Field label="Group" hint="Sites with the same group stand together.">
                                        {({ id, describedBy }) => (
                                            <TextInput
                                                id={id}
                                                value={site.group ?? ''}
                                                list="site-groups"
                                                maxLength={40}
                                                placeholder="No group"
                                                autoComplete="off"
                                                aria-describedby={describedBy}
                                                onChange={(event) =>
                                                    edit(site.id, { group: event.target.value || null })
                                                }
                                            />
                                        )}
                                    </Field>
                                    <label
                                        htmlFor={`domain-${site.id}`}
                                        className="flex cursor-pointer items-start gap-2.5 text-[12.5px] text-fg-2 pointer-coarse:min-h-11 pointer-coarse:items-center"
                                    >
                                        <Checkbox
                                            id={`domain-${site.id}`}
                                            checked={site.show_domain}
                                            onCheckedChange={(checked) => edit(site.id, { show_domain: checked })}
                                        />
                                        <span className="min-w-0 [overflow-wrap:anywhere]">
                                            Show <span className="font-mono text-[11.5px]">{domain}</span>
                                        </span>
                                    </label>
                                    <div>
                                        <Button
                                            size="sm"
                                            variant="default"
                                            onClick={() => {
                                                setSaid(`Removed ${name}.`);
                                                onChange(sites.filter((other) => other.id !== site.id));
                                                requestAnimationFrame(() => add.current?.focus());
                                            }}
                                        >
                                            Remove from the page<span className="sr-only">: {name}</span>
                                        </Button>
                                    </div>
                                </div>
                            </li>
                        );
                    })}
                </ul>
            )}
            {left.length > 0 && room > 0 ? (
                <Picker
                    ref={add}
                    label="Add a site"
                    value=""
                    placeholder="Add a site…"
                    searchPlaceholder="Find a site"
                    invalid={Boolean(errors.sites)}
                    describedBy={errors.sites ? 'sites-error' : undefined}
                    options={left.flatMap((section) => [
                        ...(section.sites.length > 1 && section.sites.length <= room
                            ? [
                                  {
                                      value: `all:${section.id}`,
                                      label: `All ${section.sites.length} sites`,
                                      group: section.name,
                                  },
                              ]
                            : []),
                        ...section.sites.map((option) => ({
                            value: `site:${option.id}`,
                            label: option.domain,
                            group: section.name,
                        })),
                    ])}
                    onChange={(choice) => {
                        const [kind, id] = choice.split(':');
                        const section = left.find((one) => one.id === id);
                        const option = options.find((site) => site.id === id);
                        if (kind === 'all' && section) {
                            addAll(section.sites, plural(section.sites.length, 'site'));
                        } else if (option) addAll([option], option.name);
                    }}
                />
            ) : (
                <p className="text-[12px] text-fg-muted">
                    {left.length > 0
                        ? `A page can show ${MOST_SITES} sites. Remove one to add another.`
                        : options.length > 0
                          ? 'Every site of this team is on the page.'
                          : 'This team has no sites yet.'}
                </p>
            )}
            {errors.sites && <ValidationMessage id="sites-error">{errors.sites}</ValidationMessage>}
            <p role="status" className="sr-only">
                {said}
            </p>
        </div>
    );
}
