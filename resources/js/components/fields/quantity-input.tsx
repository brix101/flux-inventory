import { DecimalInput, type DecimalInputProps } from './decimal-input';

/** A quantity with up to 3 decimals (kg, litres), as a string in and out, with its unit after the number. */
export function QuantityInput({ unit, ...props }: DecimalInputProps & { unit?: string }) {
    return <DecimalInput {...props} scale={3} after={unit} />;
}
