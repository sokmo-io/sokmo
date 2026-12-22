import { PageHeader } from '@/components/PageHeader';
import { StatusPageForm } from '@/components/StatusPageForm';
import { defaultLook } from '@/lib/statusPages';
import type { StatusPageFormProps } from '@/types/pages';

export default function CreateStatusPage({ slug, address, sites }: StatusPageFormProps & { slug: string }) {
    const [only] = sites;
    return (
        <>
            <PageHeader
                title="New status page"
                description="Choose what visitors see. The page stays private until you publish it."
                crumbs={[{ label: 'Status pages', href: '/status-pages' }, { label: 'New status page' }]}
            />
            <StatusPageForm
                initial={{
                    name: '',
                    slug,
                    indexable: false,
                    sites:
                        sites.length === 1 ? [{ id: only.id, name: only.name, show_domain: false, group: null }] : [],
                    look: defaultLook,
                }}
                address={address}
                options={sites}
            />
        </>
    );
}
