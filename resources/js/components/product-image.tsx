import { PackageIcon } from 'lucide-react';
import { useState } from 'react';

import { cn } from '@/lib/utils';

interface Props {
    /** The image URL from the server, or `null` when the product has none. */
    src: string | null;
    /** The product's name, read out for the picture; `''` where the name is already next to it (lists). */
    alt: string;
    /** The box's size, such as `size-10` (it's always square). */
    className?: string;
    /** `lazy` for lists, so rows below the fold load only when scrolled to. */
    loading?: 'lazy' | 'eager';
}

/**
 * A product's picture fitted inside a square box, never cropped (the user's decision), or a
 * package icon when it has none or the picture fails to load.
 */
export function ProductImage({ src, alt, className, loading = 'eager' }: Props) {
    // Keyed by URL, so a new picture (a new `?v=`) gets another try after a failed one.
    const [failed, setFailed] = useState<string | null>(null);
    const showImage = src !== null && failed !== src;

    return (
        <span
            className={cn(
                'flex aspect-square shrink-0 items-center justify-center overflow-hidden rounded-md border bg-muted/40',
                className,
            )}
        >
            {showImage ? (
                <img
                    src={src}
                    alt={alt}
                    loading={loading}
                    decoding="async"
                    className="size-full object-contain"
                    onError={() => setFailed(src)}
                />
            ) : (
                <PackageIcon
                    className="size-1/2 max-h-16 max-w-16 text-muted-foreground/60"
                    {...(alt === '' ? { 'aria-hidden': true } : { role: 'img', 'aria-label': `${alt}: no image` })}
                />
            )}
        </span>
    );
}
