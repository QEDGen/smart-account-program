// Live behavioral reproducers for the deep-sweep policy findings.
import "./suites/program-config-init"; // initializes global ProgramConfig/treasury
import "./suites/instructions/hookAuthorityDrain";       // Finding A (HIGH)  - hook signs arbitrary CPI as HOOK_AUTHORITY
import "./suites/instructions/settingsChangePolicy";     // Finding B (MED)   - SettingsChange policy drops the mutation
import "./suites/instructions/policyDestinationRecheck"; // Finding C (MED)   - async execute skips destination allowlist
