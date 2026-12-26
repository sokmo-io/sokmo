import { useState } from 'react';

import { Card, CardHeader } from '@/components/Card';
import { Segmented } from '@/components/Segmented';
import type { StatusPageImage } from '@/types/models';

import { PageFrame } from './PageFrame';

const widths = { desktop: 1100, phone: 390 };

export function Preview({ html, images, failed }: { html: string | null; images: StatusPageImage[]; failed: boolean }) {
    const [screen, setScreen] = useState<keyof typeof widths>(() => (window.innerWidth < 640 ? 'phone' : 'desktop'));
    return (
        <Card as="section" aria-labelledby="preview-title" className="overflow-hidden">
            <CardHeader
                id="preview-title"
                icon="overview"
                title="Preview"
                description={failed ? 'Couldn’t update the preview' : 'With real data'}
                actions={
                    <Segmented
                        filter={false}
                        label="Width of the preview"
                        value={screen}
                        onChange={setScreen}
                        options={[
                            { value: 'desktop', label: 'Desktop' },
                            { value: 'phone', label: 'Phone' },
                        ]}
                    />
                }
            />
            {html ? (
                <PageFrame
                    title="Preview of the status page"
                    html={html}
                    images={images}
                    width={widths[screen]}
                    className="h-[max(24rem,calc(100dvh-15rem))] border-t border-line"
                />
            ) : (
                <div className="h-[max(24rem,calc(100dvh-15rem))] border-t border-line bg-canvas" />
            )}
        </Card>
    );
}
