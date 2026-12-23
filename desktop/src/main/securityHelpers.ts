// Shared security helpers for the Electron main process, extracted from
// server/security.ts so main-process tooling does not depend on the Node
// server tree (R8). The main process must not import ../server/* after R8.
// ---------------------------------------------------------------------------
// Secret Redaction (for logs, errors, and immutable audit trail)
// ---------------------------------------------------------------------------

const REDACTION_PATTERNS: Array<[RegExp, string]> = [
  // PEM-encoded private keys (multiline, before any single-token rule can split them)
  [/-----BEGIN[A-Z ]*PRIVATE KEY-----[\s\S]*?-----END[A-Z ]*PRIVATE KEY-----/g, '[REDACTED_PRIVATE_KEY]'],
  // JSON fields that carry credentials verbatim (logs of request/response bodies)
  [
    /(["'](?:password|passwd|secret|token|access_token|accessToken|refresh_token|refreshToken|apiKey|api_key|client_secret|clientSecret|authorization|authHeader)["']\s*:\s*["'])[^"']+(["'])/gi,
    '$1[REDACTED]$2',
  ],
  // Token patterns close with a negative lookahead instead of \b: a trailing
  // word boundary does not exist after '-' or '_', which are part of these
  // alphabets, so the last separator would stay in the clear.
  // Signed JSON Web Tokens
  [/\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{4,}(?![A-Za-z0-9_-])/g, '[REDACTED_JWT]'],
  [/\bBearer\s+[A-Za-z0-9._~+/=-]{8,}/gi, 'Bearer [REDACTED]'],
  [/\bBasic\s+[A-Za-z0-9+/=]{8,}/gi, 'Basic [REDACTED]'],
  [/\bghp_[A-Za-z0-9]{16,}(?![A-Za-z0-9])/g, '[REDACTED_GITHUB_TOKEN]'],
  [/\bgithub_pat_[A-Za-z0-9_]{16,}(?![A-Za-z0-9_])/g, '[REDACTED_GITHUB_PAT]'],
  [/\bglpat-[A-Za-z0-9_-]{20,}(?![A-Za-z0-9_-])/g, '[REDACTED_GITLAB_TOKEN]'],
  [/\bnpm_[A-Za-z0-9]{20,}(?![A-Za-z0-9])/g, '[REDACTED_NPM_TOKEN]'],
  [/\bsk-[A-Za-z0-9_-]{16,}(?![A-Za-z0-9_-])/g, '[REDACTED_API_KEY]'],
  [/\b(?:sk|rk)_(?:live|test)_[A-Za-z0-9]{16,}(?![A-Za-z0-9])/g, '[REDACTED_STRIPE_KEY]'],
  [/\bAIza[0-9A-Za-z_-]{30,}(?![A-Za-z0-9_-])/g, '[REDACTED_GOOGLE_API_KEY]'],
  [/\b(?:AKIA|ASIA)[0-9A-Z]{16}(?![A-Za-z0-9])/g, '[REDACTED_AWS_ACCESS_KEY]'],
  [/\bxox[baprs]-[A-Za-z0-9_-]{12,}(?![A-Za-z0-9_-])/g, '[REDACTED_SLACK_TOKEN]'],
  [/(\b(?:x-api-key|x-auth-token|api[_-]?key|access[_-]?token|refresh[_-]?token|client[_-]?secret)\b\s*[:=]\s*["']?)[^\s"',;}&]+/gi, '$1[REDACTED]'],
  [/https:\/\/hooks\.slack\.com\/services\/[A-Za-z0-9/_-]+/gi, '[REDACTED_SLACK_WEBHOOK]'],
  [/autcir-enc:v1:[A-Za-z0-9_-]+:[A-Za-z0-9_-]+:[A-Za-z0-9_-]+/g, '[REDACTED_SEALED_SECRET]'],
  [/([?&](?:token|api_key|apikey|secret|password|key)=)[^&\s]+/gi, '$1[REDACTED]'],
  [/([?&](?:access_token|refresh_token|auth|auth_token|signature|sig|credential|session|code)=)[^&\s]+/gi, '$1[REDACTED]'],
  [/(https?:\/\/)[^:/\s@]+:[^/\s@]+@/gi, '$1[REDACTED]@'],
];

export function redactSecrets(input: string): string {
  let out = input;
  for (const [pattern, replacement] of REDACTION_PATTERNS) {
    out = out.replace(pattern, replacement);
  }
  return out;
}
