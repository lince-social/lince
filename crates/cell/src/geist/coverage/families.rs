// The Action family owns these subcommands. Keep native syntax and wire
// comparison separate: the build reads the item, the Cell asks JsonSchema.
// The last column is the actual enclosing Action and the argument path.
macro_rules! nested_actions {
    ($consume:ident) => {
        $consume! {
            ("identity", "nucleus/src/identity.rs", "Command", nucleus::identity::Command, "identity", "/request"),
            ("trust-analysis", "nucleus/src/trust_analysis/commands.rs", "Command", nucleus::trust_analysis::commands::Command, "trust-analysis", "/request"),
            ("trust-claims", "nucleus/src/trust_analysis/claims/commands.rs", "Command", nucleus::trust_analysis::claims::commands::Command, "trust-analysis", "/request/request"),
            ("trust-recipes", "nucleus/src/trust_analysis/claims/recipes/commands.rs", "Command", nucleus::trust_analysis::claims::recipes::commands::Command, "trust-analysis", "/request/request/request"),
            ("trust-custody", "nucleus/src/trust_analysis/custody.rs", "Command", nucleus::trust_analysis::custody::Command, "trust-analysis", "/request/request"),
            ("trust-remote", "nucleus/src/trust_analysis/remote.rs", "Command", nucleus::trust_analysis::remote::Command, "trust-analysis", "/request/request"),
            ("trust-serving", "nucleus/src/trust_analysis/serving/review.rs", "Command", nucleus::trust_analysis::serving::Command, "trust-analysis", "/request/request"),
            ("transfer-receipt", "nucleus/src/transfer/receipt/command.rs", "Command", nucleus::transfer::receipt::Command, "transfer-receipt", "/request"),
            ("receipt-delivery", "nucleus/src/transfer/receipt_delivery/command.rs", "Command", nucleus::transfer::receipt_delivery::Command, "transfer-receipt", "/request/request"),
            ("transfer-outcome", "nucleus/src/transfer/outcome.rs", "Request", nucleus::transfer::outcome::Request, "record-transfer-outcome", "/request"),
            ("vocabulary", "nucleus/src/vocabulary.rs", "Command", nucleus::vocabulary::Command, "vocabulary", "/request"),
            ("knowledge", "nucleus/src/knowledge.rs", "Command", nucleus::knowledge::Command, "knowledge", "/request"),
            ("sources", "engine/src/sources.rs", "Command", engine::sources::Command, "sources", "/request"),
            ("demeter", "engine/src/demeter.rs", "Command", engine::demeter::Command, "demeter", "/request"),
            ("optimization", "engine/src/optimization.rs", "Command", engine::optimization::Command, "optimize", "/request"),
            ("saved-location", "nucleus/src/vocabulary.rs", "SavedLocationCommand", nucleus::vocabulary::SavedLocationCommand, "saved-location", "/request"),
            ("plugins", "nucleus/src/plugins.rs", "Command", nucleus::plugins::Command, "plugins", "/request"),
            ("location", "nucleus/src/location.rs", "Command", nucleus::location::Command, "location", "/request"),
            ("visibility", "nucleus/src/visibility.rs", "Command", nucleus::visibility::Command, "visibility", "/request"),
            ("audience", "nucleus/src/visibility/plan.rs", "Command", nucleus::visibility::plan::Command, "audience", "/request"),
            ("workspace-sync", "engine/src/workspace_sync.rs", "Command", engine::workspace_sync::Command, "workspace", "/request/command"),
            ("workspace-record-edit", "engine/src/workspace_sync.rs", "RecordEdit", engine::workspace_sync::RecordEdit, "workspace", "/request/command/change/edits/*"),
            ("command-configuration", "nucleus/src/command.rs", "Command", nucleus::command::Command, "save-karma-command", "/configuration"),
            ("sand-package", "nucleus/src/sand_package.rs", "Command", nucleus::sand_package::Command, "sand-package", "/request"),
            ("social", "nucleus/src/social.rs", "Command", nucleus::social::Command, "social", "/request"),
            ("record-change", "engine/src/record_change.rs", "Mutation", engine::record_change::Mutation, "change-record", "/request/mutation"),
            ("rule-preview", "engine/src/karma_preview.rs", "Input", engine::karma_preview::Input, "preview-karma-proposal", "/request/inputs/*"),
            ("record-extensions", "nucleus/src/record_extension.rs", "Request", nucleus::record_extension::Request, "record-extensions", "/request"),
            ("directory-sync", "engine/src/file_sync/directory.rs", "Request", engine::file_sync::Request, "directory-sync", "/request"),
            ("signal-endpoints", "engine/src/signal_endpoints.rs", "Request", engine::signal_endpoints::Request, "signal-endpoints", "/request"),
        }
    };
}
