import { type SharedData } from '@/types';
import { usePage } from '@inertiajs/react';

/** Whether the user sets their share per transaction (the `TransactionShare` flag). */
export function useTransactionShareFlag(): boolean {
    return usePage<SharedData>().props.features?.transactionShare === true;
}
