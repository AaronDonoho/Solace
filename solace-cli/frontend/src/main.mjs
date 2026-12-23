import { main } from '../build/dev/javascript/frontend/frontend.mjs';
import { guard, report_errors } from './shell.mjs';

report_errors();
guard(document);

main();
