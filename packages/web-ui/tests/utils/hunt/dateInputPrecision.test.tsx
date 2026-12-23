import {describe, expect, it, vi} from 'vitest';
import {fireEvent, render, screen} from '@testing-library/react';
import {DateInput} from '@/components/ui/DateInput';
import type {DateInputMode} from '@/utils/dateInput';

/** Spinners, in order: year, hours, minutes, seconds (time mode has no year). */
function changeSpinner(value: string, mode: DateInputMode, index: number, next: string) {
    const onChange = vi.fn();
    render(<DateInput value={value} mode={mode} onChange={onChange} />);
    fireEvent.change(screen.getAllByRole('spinbutton')[index], {target: {value: next}});
    return onChange.mock.calls.at(-1)?.[0];
}

describe('DateInput changes only the edited part', () => {
    it('control: whole seconds', () => {
        expect(changeSpinner('2026-03-01 10:00:00', 'datetime', 1, '11')).toBe(
            '2026-03-01 11:00:00',
        );
    });
    it('keeps fractional seconds of a DATETIME(6)', () => {
        expect(changeSpinner('2026-03-01 10:00:00.123456', 'datetime', 1, '11')).toBe(
            '2026-03-01 11:00:00.123456',
        );
    });
    it('keeps the UTC marker of an ISO text value', () => {
        expect(changeSpinner('2026-03-01T10:00:00Z', 'datetime', 1, '11')).toMatch(/Z$/);
    });
    it('keeps the offset', () => {
        expect(changeSpinner('2026-03-01 10:00:00+05:30', 'datetime', 1, '11')).toMatch(
            /\+05:30$/,
        );
    });
});

describe('DateInput with a MySQL TIME', () => {
    it('control: a time of day', () => {
        expect(changeSpinner('10:30:15', 'time', 1, '31')).toBe('10:31:15');
    });
    it('keeps hours above 23', () => {
        expect(changeSpinner('100:30:15', 'time', 1, '31')).toBe('100:31:15');
    });
    it('keeps a negative time', () => {
        expect(changeSpinner('-01:30:15', 'time', 1, '31')).toBe('-01:31:15');
    });
});
