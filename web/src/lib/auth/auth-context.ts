import { createContext, useContext } from "react";

const PLACEHOLDER_KEY = "pk_test_replace_me";

export function isValidClerkPublishableKey(key: string | undefined): key is string {
  if (key === undefined) {
    return false;
  }
  const trimmed = key.trim();
  return trimmed.length > 0 && trimmed !== PLACEHOLDER_KEY;
}

export interface AuthSession {
  isConfigured: boolean;
  isLoaded: boolean;
  isSignedIn: boolean;
  userId: string | null;
  displayName: string | null;
  avatarUrl: string | null;
  getToken: () => Promise<string | null>;
  signOut: () => Promise<void>;
}

export const AuthSessionContext = createContext<AuthSession | null>(null);

export function useAuthSession(): AuthSession {
  const ctx = useContext(AuthSessionContext);
  if (ctx === null) {
    throw new Error("useAuthSession must be used within an AuthProvider");
  }
  return ctx;
}
