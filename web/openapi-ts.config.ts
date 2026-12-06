import { defineConfig } from '@hey-api/openapi-ts';

export default defineConfig({
  input: '../crates/kinet-api/openapi.json',
  output: 'src/generated/api',
  plugins: [
    '@hey-api/client-fetch',
    { name: '@hey-api/typescript', enums: 'javascript' },
    '@hey-api/sdk',
  ],
});
