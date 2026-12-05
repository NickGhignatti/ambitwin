// set tests use .contains(): cedar's `in` means entity hierarchy and silently denies

// no admin bypass: a platform admin joins a domain to look inside it
permit(principal, action == Action::"Read", resource)
when { principal.domainsAsStandardCustomer.contains(resource.domain) };

permit(principal, action == Action::"Edit", resource)
when { principal.domainsAsBusinessStaff.contains(resource.domain) };

// self-removal never gets here: it is an identity check made before cedar
permit(principal, action == Action::"ManageDomain", resource)
when { principal.domainsAsBusinessAdmin.contains(resource.domain) };

// global gate; operators set the tier, so it travels in context
permit(principal, action == Action::"ModelOverride", resource)
when { principal.maxRoleWeight >= context.requiredWeight };

// global gate, fixed at admin (100 in roles.json)
permit(principal, action == Action::"IngestDocuments", resource)
when { principal.maxRoleWeight >= 100 };
