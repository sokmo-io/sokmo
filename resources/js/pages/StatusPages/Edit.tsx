import { PageHeader } from '@/components/PageHeader';
import { Editor } from '@/components/status-page/Editor';
import type { StatusPagesEditPageProps } from '@/types/pages';

export default function EditStatusPage({
    page,
    domain_status,
    record,
    address,
    sites,
    new_sites,
}: StatusPagesEditPageProps) {
    const { id, published, images, ...fields } = page;
    return (
        <>
            <PageHeader
                title={`Edit ${page.name}`}
                description={
                    published
                        ? 'Visitors see your changes as soon as you save.'
                        : 'Nobody sees this page until you publish it.'
                }
                crumbs={[
                    { label: 'Status pages', href: '/status-pages' },
                    { label: page.name, href: `/status-pages/${id}` },
                    { label: 'Edit' },
                ]}
            />
            <Editor
                id={id}
                published={published}
                initial={fields}
                images={images}
                address={address}
                domainStatus={domain_status}
                record={record}
                options={sites}
                fresh={new_sites}
            />
        </>
    );
}
