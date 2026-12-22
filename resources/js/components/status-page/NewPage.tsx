import { useForm } from '@inertiajs/react';
import { useRef, useState, type FormEvent } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { Field, TextInput, ValidationMessage } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import { SiteChooser } from '@/components/SiteChooser';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import {
    asChoice,
    defaultLook,
    MOST_SITES,
    sectionsBy,
    usualSections,
    type Sections,
    type StatusPageFields,
} from '@/lib/statusPages';
import { plural } from '@/lib/format';
import { compact } from '@/lib/validate';
import type { StatusSiteOption } from '@/types/models';

import { Frame } from './Frame';
import { Preview } from './Preview';
import { usePreview } from './usePreview';

interface NewPageProps {
    slug: string;
    options: StatusSiteOption[];
    chosen: string[];
}

/** Only what a page cannot do without. The editor opens next, with everything else. */
export function NewPage({ slug, options, chosen: start }: NewPageProps) {
    const from = options.filter((site) => start.includes(site.id));
    // Ticking more than a page can show would only lead to a refusal.
    const tooMany = from.length > MOST_SITES ? from.length : 0;
    const first = tooMany > 0 ? [] : from;
    const fromName = sectionsBy(startingSections(from, options), from)[0]?.name;
    const form = useForm<StatusPageFields>({
        name: nameFor(first, options),
        slug,
        indexable: false,
        sites: first.map(asChoice),
        look: defaultLook,
    });
    /** The name follows the sites until somebody writes one. */
    const [named, setNamed] = useState(false);
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const { data, errors } = form;
    const preview = usePreview({ ...data, images: [] }, options);
    const chosen = new Set(data.sites.map((site) => site.id));

    function choose(ids: string[], on: boolean) {
        const next = new Set(chosen);
        for (const id of ids) {
            if (on) next.add(id);
            else next.delete(id);
        }
        const picked = options.filter((site) => next.has(site.id));
        form.setData((current) => ({
            ...current,
            sites: picked.map(asChoice),
            name: named ? current.name : nameFor(picked, options),
        }));
        form.clearErrors(...(named ? (['sites'] as const) : (['sites', 'name'] as const)));
    }

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        const problems = compact<string>({
            name: data.name.trim() ? undefined : 'Give the page a name.',
            sites:
                data.sites.length === 0
                    ? 'Choose at least one site.'
                    : data.sites.length > MOST_SITES
                      ? `A page can show at most ${MOST_SITES} sites. Choose fewer, or make a page for each product.`
                      : undefined,
        });
        form.clearErrors();
        if (Object.keys(problems).length > 0) {
            form.setError(problems as Record<keyof StatusPageFields, string>);
            focusError();
            return;
        }
        form.post('/status-pages', { preserveScroll: true, onError: focusError });
    }

    return (
        <Frame preview={<Preview html={preview.html} images={[]} failed={preview.failed} />}>
            <Card as="section" aria-label="New page">
                <form ref={formRef} onSubmit={submit} noValidate className="flex min-w-0 flex-col gap-4 p-4">
                    <Field label="Name" hint="The title visitors see." error={errors.name}>
                        {({ id, describedBy, invalid }) => (
                            <TextInput
                                id={id}
                                aria-describedby={describedBy}
                                aria-invalid={invalid}
                                value={data.name}
                                onChange={(event) => {
                                    setNamed(event.target.value !== '');
                                    form.setData('name', event.target.value);
                                    form.clearErrors('name');
                                }}
                                maxLength={80}
                                placeholder="Acme status"
                                autoComplete="off"
                            />
                        )}
                    </Field>

                    <fieldset
                        className="flex min-w-0 flex-col gap-2"
                        aria-describedby={errors.sites ? 'sites-error' : undefined}
                    >
                        <legend className="mb-1.5 text-[12.5px] font-medium text-fg">Sites to show</legend>
                        {tooMany > 0 && (
                            <p className="text-[12.5px] leading-relaxed text-fg-2 [overflow-wrap:anywhere]">
                                {fromName} has {plural(tooMany, 'site')}, and a page can show {MOST_SITES}. So none is
                                chosen yet. Choose the ones your visitors use, or make more than one page.
                            </p>
                        )}
                        <SiteChooser
                            options={options}
                            chosen={chosen}
                            onChoose={choose}
                            start={start}
                            startBy={startingSections(from, options)}
                            most={MOST_SITES}
                            invalid={Boolean(errors.sites)}
                            listClassName="max-h-[max(18rem,calc(100dvh-30rem))]"
                            empty="This team has no sites yet."
                        />
                        {errors.sites && <ValidationMessage id="sites-error">{errors.sites}</ValidationMessage>}
                    </fieldset>

                    <FormAlert messages={[errors.slug]} />
                    <ActionBar cancel="/status-pages" busy={form.processing}>
                        <Button type="submit" variant="primary" loading={form.processing} loadingText="Creating…">
                            Create page
                        </Button>
                    </ActionBar>
                </form>
            </Card>
        </Frame>
    );
}

/** Servers for somebody who came from one of the servers of a project. */
function startingSections(first: StatusSiteOption[], options: StatusSiteOption[]): Sections {
    const [server, ...more] = sectionsBy('server', first);
    const whole = options.filter((site) => site.project_id === first[0]?.project_id).length === first.length;
    return server && first.length > 1 && more.length === 0 && !whole ? 'server' : usualSections(options);
}

/**
 * What most people would write: the site for one site, the project for most of its sites. The first
 * project of a team is called Default, which tells visitors nothing.
 */
function nameFor(sites: StatusSiteOption[], options: StatusSiteOption[]): string {
    if (sites.length === 1) return `${sites[0].name} status`;
    const [project, ...others] = sectionsBy('project', sites);
    if (!project || others.length > 0 || project.name === 'Default') return '';
    const all = options.filter((site) => site.project_id === project.id).length;
    return sites.length * 2 > all ? `${project.name} status` : '';
}
