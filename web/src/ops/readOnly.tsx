import { createContext, useContext, type ReactNode } from 'react';

const ReadOnlyContext = createContext(false);

/** Marks the workbench below it as read-only, as when a super admin browses a tenant. */
export const ReadOnlyProvider = ReadOnlyContext.Provider;

/** Whether the workbench is read-only. The API enforces the same rule. */
export function useReadOnly(): boolean {
  return useContext(ReadOnlyContext);
}

/** Renders controls that change data, and nothing while the workbench is read-only. */
export function EditOnly({ children }: { children: ReactNode }) {
  return useReadOnly() ? null : <>{children}</>;
}
