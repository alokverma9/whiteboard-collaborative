import { ApiError } from "./client";
import { ERROR_CONTENT } from "../content/strings";

export function describeApiError(error: unknown): {
  message: string;
  requestId: string | undefined;
} {
  if (error instanceof ApiError) {
    if (error.isNetworkError) {
      return { message: ERROR_CONTENT.network, requestId: error.requestId };
    }
    switch (error.code) {
      case "unauthenticated":
        return { message: ERROR_CONTENT.sessionExpired, requestId: error.requestId };
      case "not_found":
      case "forbidden":
        return { message: ERROR_CONTENT.notFound, requestId: error.requestId };
      case "rate_limited":
        return { message: ERROR_CONTENT.rateLimited, requestId: error.requestId };
      default:
        return { message: ERROR_CONTENT.generic, requestId: error.requestId };
    }
  }
  return { message: ERROR_CONTENT.generic, requestId: undefined };
}
