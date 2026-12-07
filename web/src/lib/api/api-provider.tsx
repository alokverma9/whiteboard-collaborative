import { QueryClientProvider, type QueryClient } from "@tanstack/react-query";
import { useMemo, useState, type ReactNode } from "react";
import { useAuthSession } from "../auth/auth-context";
import { ApiContext } from "./api-context";
import { createApiClient, type ApiClient } from "./client";
import { createQueryClient } from "./query-client";

export interface ApiProviderProps {
  children: ReactNode;
  baseUrl?: string;
  queryClient?: QueryClient;
  client?: ApiClient;
}

export function ApiProvider({
  children,
  baseUrl,
  queryClient: externalQueryClient,
  client: externalClient,
}: ApiProviderProps) {
  const { getToken } = useAuthSession();
  const [internalQueryClient] = useState<QueryClient>(() => createQueryClient());
  const activeQueryClient = externalQueryClient ?? internalQueryClient;

  const apiBaseUrl = baseUrl ?? import.meta.env.VITE_API_URL ?? "http://localhost:8080";

  const client = useMemo(
    () =>
      externalClient ??
      createApiClient({
        baseUrl: apiBaseUrl,
        getToken,
      }),
    [externalClient, apiBaseUrl, getToken],
  );

  return (
    <QueryClientProvider client={activeQueryClient}>
      <ApiContext.Provider value={client}>{children}</ApiContext.Provider>
    </QueryClientProvider>
  );
}
