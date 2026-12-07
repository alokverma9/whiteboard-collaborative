import { ClerkProvider, useAuth, useClerk, useUser } from "@clerk/react";
import { useCallback, useMemo, type ReactNode } from "react";
import { AuthSessionContext, isValidClerkPublishableKey, type AuthSession } from "./auth-context";

function ClerkSessionBridge({ children }: { children: ReactNode }) {
  const { isLoaded, isSignedIn, userId, getToken } = useAuth();
  const { user } = useUser();
  const { signOut } = useClerk();

  const getFreshToken = useCallback(async () => {
    if (!isSignedIn) {
      return null;
    }
    return getToken();
  }, [getToken, isSignedIn]);

  const handleSignOut = useCallback(async () => {
    await signOut();
  }, [signOut]);

  const value = useMemo<AuthSession>(
    () => ({
      isConfigured: true,
      isLoaded,
      isSignedIn: Boolean(isSignedIn),
      userId: userId ?? null,
      displayName: user?.fullName ?? user?.username ?? user?.firstName ?? null,
      avatarUrl: user?.imageUrl ?? null,
      getToken: getFreshToken,
      signOut: handleSignOut,
    }),
    [
      isLoaded,
      isSignedIn,
      userId,
      user?.fullName,
      user?.username,
      user?.firstName,
      user?.imageUrl,
      getFreshToken,
      handleSignOut,
    ],
  );

  return <AuthSessionContext.Provider value={value}>{children}</AuthSessionContext.Provider>;
}

export interface AuthProviderProps {
  children: ReactNode;
  publishableKey?: string;
  sessionOverride?: AuthSession;
}

const UNCONFIGURED_SESSION: AuthSession = {
  isConfigured: false,
  isLoaded: true,
  isSignedIn: false,
  userId: null,
  displayName: null,
  avatarUrl: null,
  getToken: () => Promise.resolve(null),
  signOut: () => Promise.resolve(undefined),
};

export function AuthProvider({ children, publishableKey, sessionOverride }: AuthProviderProps) {
  if (sessionOverride !== undefined) {
    return (
      <AuthSessionContext.Provider value={sessionOverride}>{children}</AuthSessionContext.Provider>
    );
  }

  const resolvedKey = publishableKey ?? import.meta.env.VITE_CLERK_PUBLISHABLE_KEY;
  if (!isValidClerkPublishableKey(resolvedKey)) {
    return (
      <AuthSessionContext.Provider value={UNCONFIGURED_SESSION}>
        {children}
      </AuthSessionContext.Provider>
    );
  }

  return (
    <ClerkProvider
      publishableKey={resolvedKey}
      signInUrl="/sign-in"
      signUpUrl="/sign-up"
      afterSignOutUrl="/"
    >
      <ClerkSessionBridge>{children}</ClerkSessionBridge>
    </ClerkProvider>
  );
}
