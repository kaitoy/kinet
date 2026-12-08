import { createContext, useContext, type ReactNode } from 'react';
import { DEFAULT_TICKET_SCHEMA } from '../shared/ticketSchema';
import type { TicketSchemaBundle } from '../shared/types';

const TicketSchemaContext = createContext<TicketSchemaBundle>(DEFAULT_TICKET_SCHEMA);

/** Props for {@link TicketSchemaProvider}. */
export interface TicketSchemaProviderProps {
  /** Active ticket field and option schema bundle synced from local SQLite (or test fixture). */
  schema: TicketSchemaBundle;
  /** Child workspace components consuming the ticket schema. */
  children: ReactNode;
}

/**
 * Provides the synced {@link TicketSchemaBundle} to Operator Workbench components
 * with zero network wait.
 */
export function TicketSchemaProvider({ schema, children }: TicketSchemaProviderProps) {
  return <TicketSchemaContext.Provider value={schema}>{children}</TicketSchemaContext.Provider>;
}

/**
 * Return the active Operator Workbench {@link TicketSchemaBundle}, falling back to
 * {@link DEFAULT_TICKET_SCHEMA} when rendered standalone outside {@link TicketSchemaProvider}.
 */
export function useOpsTicketSchema(): TicketSchemaBundle {
  return useContext(TicketSchemaContext);
}
