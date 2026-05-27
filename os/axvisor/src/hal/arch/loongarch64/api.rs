struct ArchIfImpl;

const _: ArchIfImpl = ArchIfImpl;

pub(super) fn init_platform_irq_injector() {}

#[axvisor_api::api_impl]
impl axvisor_api::arch::ArchIf for ArchIfImpl {}
