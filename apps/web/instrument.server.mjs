import * as Sentry from "@sentry/tanstackstart-react";

import { isUserErrorEvent } from "@grail/user-error";

import { sanitizeServerErrorEvent } from "./instrument.server-sanitization.mjs";

Sentry.init({
  dsn: process.env.SENTRY_DSN,
  environment: process.env.SENTRY_ENVIRONMENT ?? "development",
  release: process.env.APP_VERSION
    ? `grail-web@${process.env.APP_VERSION}`
    : undefined,
  sendDefaultPii: false,
  integrations: [
    Sentry.httpIntegration({ trackIncomingRequestsAsSessions: false }),
  ],
  beforeSend(event) {
    if (isUserErrorEvent(event)) return null;
    return sanitizeServerErrorEvent(event);
  },
  initialScope: {
    tags: {
      "service.name": "web",
      "service.namespace": "grail",
      "grail.surface": "web_server",
    },
  },
});
