import type { ComponentProps, ReactNode } from 'react';

import { InputGroup, InputGroupAddon, InputGroupInput, InputGroupText } from '@/components/ui/input-group';

import { acceptsDecimal, padDecimal } from './decimal';

export type DecimalInputProps = Omit<
    ComponentProps<'input'>,
    'value' | 'onChange' | 'type' | 'inputMode' | 'prefix'
> & {
    /** The decimal as a string, such as `"12.50"`; `""` when empty. */
    value: string;
    onChange: (value: string) => void;
};

/**
 * A text field for an exact decimal with `scale` decimals. Keystrokes that would make it invalid are ignored and on
 * blur it is padded to the scale, all with string work: the value never becomes a JS number.
 */
export function DecimalInput({
    value,
    onChange,
    onBlur,
    scale,
    before,
    after,
    className,
    ...props
}: DecimalInputProps & { scale: number; before?: ReactNode; after?: ReactNode }) {
    return (
        <InputGroup className={className}>
            {before !== undefined && (
                <InputGroupAddon>
                    <InputGroupText>{before}</InputGroupText>
                </InputGroupAddon>
            )}
            <InputGroupInput
                {...props}
                type="text"
                inputMode="decimal"
                autoComplete="off"
                className="text-right tabular-nums"
                value={value}
                onChange={(event) => {
                    if (acceptsDecimal(event.target.value, scale)) {
                        onChange(event.target.value);
                    }
                }}
                onBlur={(event) => {
                    const padded = padDecimal(value, scale);
                    if (padded !== value) {
                        onChange(padded);
                    }
                    onBlur?.(event);
                }}
            />
            {after !== undefined && (
                <InputGroupAddon align="inline-end">
                    <InputGroupText>{after}</InputGroupText>
                </InputGroupAddon>
            )}
        </InputGroup>
    );
}
