import { PageHeader } from '@/components/PageHeader';
import { NewPage } from '@/components/status-page/NewPage';
import type { StatusPagesCreatePageProps } from '@/types/pages';

export default function CreateStatusPage({ slug, sites, chosen }: StatusPagesCreatePageProps) {
    return (
        <>
            <PageHeader
                title="New status page"
                description="For a whole product or a single site. You can change the look next, and nobody sees the page until you publish it."
                crumbs={[{ label: 'Status pages', href: '/status-pages' }, { label: 'New status page' }]}
            />
            <NewPage slug={slug} options={sites} chosen={chosen} />
        </>
    );
}
