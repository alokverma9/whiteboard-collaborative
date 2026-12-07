import { Navigate, Outlet, useLocation } from "react-router";
import { Skeleton } from "../components/ui/skeleton";
import { useAuthSession } from "../lib/auth/auth-context";
import { NAV_CONTENT } from "../lib/content/strings";

export function ProtectedRoute() {
  const { isLoaded, isSignedIn } = useAuthSession();
  const location = useLocation();

  if (!isLoaded) {
    return (
      <div
        className="mx-auto max-w-[1280px] px-4 py-8 sm:px-6"
        aria-label={NAV_CONTENT.loadingSession}
        aria-busy="true"
      >
        <Skeleton className="h-8 w-44" />
        <div className="mt-6 grid grid-cols-1 gap-4 md:grid-cols-2 lg:grid-cols-3">
          <Skeleton className="h-44 w-full" />
          <Skeleton className="h-44 w-full" />
          <Skeleton className="h-44 w-full" />
        </div>
      </div>
    );
  }

  if (!isSignedIn) {
    return <Navigate to="/sign-in" state={{ from: location.pathname }} replace />;
  }

  return <Outlet />;
}
