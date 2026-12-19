import type { ImgHTMLAttributes } from 'react';

import { cn } from '@/lib/cn';
import { iconSrc, sceneSrc, scenes, type IconName, type SceneName } from '@/lib/oyen';

type ImgProps = Omit<ImgHTMLAttributes<HTMLImageElement>, 'src' | 'width' | 'height' | 'alt'>;

interface OyenIconProps extends ImgProps {
    name: IconName;
    size?: number;
    /** Empty by default: most icons sit next to text that says the same thing. */
    alt?: string;
}

/** One of Oyen's drawn faces or logos (PNG art). For interface icons use Icon. */
export function OyenIcon({ name, size = 24, alt = '', className, style, ...rest }: OyenIconProps) {
    // A fixed square box: Tailwind's `img { max-width: 100%; height: auto }` plus a flex parent
    // (stretch, shrink) could otherwise squash an icon out of its 1:1 shape.
    return (
        <img
            src={iconSrc(name)}
            width={size}
            height={size}
            alt={alt}
            decoding="async"
            draggable={false}
            style={{ width: size, height: size, minWidth: size, ...style }}
            className={cn('aspect-square max-w-none shrink-0 object-contain select-none', className)}
            {...rest}
        />
    );
}

interface SceneProps extends ImgProps {
    name: SceneName;
    /** Overrides the scene's default description; pass "" when it is decoration. */
    alt?: string;
    priority?: boolean;
}

/**
 * A full Oyen illustration. Width and height are set so the layout does not jump.
 * Scenes load eagerly: each is about 50 KB, a page shows a handful, and lazy
 * ones stayed blank in printed pages and full-page screenshots. `priority`
 * only raises the fetch priority of the one above the fold.
 */
export function Scene({ name, alt, priority = false, className, ...rest }: SceneProps) {
    const scene = scenes[name];

    return (
        <img
            src={sceneSrc(name)}
            width={scene.width}
            height={scene.height}
            alt={alt ?? scene.alt}
            fetchPriority={priority ? 'high' : undefined}
            decoding="async"
            draggable={false}
            // A caller's own height class wins; otherwise the height follows the width.
            className={cn(!/(^|\s)(\w+:)*h-/.test(className ?? '') && 'h-auto', 'max-w-full select-none', className)}
            {...rest}
        />
    );
}
